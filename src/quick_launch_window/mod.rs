//! 標準 Win32 コントロールだけで構成する Quick Launch 画面。

mod action_menu;
mod alias_edit;
mod azure_detail;
mod azure_live;
mod azure_marker;
mod azure_tile;
mod badge;
mod configure;
mod dispatch;
mod draw;
mod draw_footer;
mod draw_icons;
mod draw_row;
mod highlight;
mod input;
mod keys;
mod layout;
mod list;
mod operations;
mod path_browse;
mod row_parts;
mod search;
mod snapshot;
mod state;
#[cfg(test)]
mod tests;
mod theme;
mod window_close;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowTextLengthW, HMENU, LBS_HASSTRINGS, LBS_NOTIFY,
    LBS_OWNERDRAWVARIABLE, RegisterClassW, SW_SHOW, SetForegroundWindow, SetWindowTextW,
    ShowWindow, WINDOW_STYLE, WM_APP, WNDCLASSW, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, Result, w};

use crate::quick_launch::Entry;
pub(crate) use configure::configure_azure;
pub use configure::{
    configure, configure_config_items, configure_dynamic, configure_settings, install_index,
    replace_browser_tabs,
};
use dispatch::dispatch;
pub use keys::handle_message;
use layout::{apply_dpi, apply_window_chrome, monitor_dpi, target_monitor};
use search::update_results;
// 寸法・配色は theme.rs に置くが、参照側は従来どおり `super::BACKGROUND`
// のように辿れるようにする (分割で呼び出し側を書き換えないため)。
// 素の `use` だと mod.rs の中でしか見えず、兄弟モジュールの `super::X` が
// 解決できない。再公開が要る。
pub(crate) use theme::*;
// State / RowKind / STATE も同じ理由で再公開する。ただしこちらは
// 可視性を広げたくないので、モジュール限定の再エクスポートにする。
pub(in crate::quick_launch_window) use state::{RowKind, STATE, State};

pub const WM_QUICK_LAUNCH_EXECUTE: u32 = WM_APP + 4;
/// `Ctrl+Shift+Enter` で選択項目を config へ登録するよう常駐部へ依頼する。
pub const WM_QUICK_LAUNCH_ADD_TO_FAVORITES: u32 = WM_APP + 6;
/// Azure DevOps の Work Item 検索スレッドが結果を返す通知。
pub const WM_QUICK_LAUNCH_AZURE_RESULTS: u32 = WM_APP + 7;
/// パスのサブディレクトリ列挙スレッドが結果を返す通知 (FR-9.25)。
pub const WM_QUICK_LAUNCH_PATH_LIST: u32 = WM_APP + 14;
pub(super) const WM_WORKSPACES_READY: u32 = WM_APP + 60;
pub(super) const WM_AGENT_SESSIONS_READY: u32 = WM_APP + 61;

pub fn show(owner: HWND, origin: Option<HWND>) -> Result<()> {
    ensure_window(owner)?;
    if let Some(window) = STATE.with(|state| state.borrow().window) {
        crate::icon::set_notify(window);
        // `cs ` の読み取りは専用スレッドで行い、完了したら一覧を更新する。
        let handle = window.0 as usize;
        crate::agent_sessions::refresh_async(move || unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(handle as *mut _)),
                WM_AGENT_SESSIONS_READY,
                WPARAM(0),
                LPARAM(0),
            );
        });
    }
    // `t ` 用。送り込みで取りこぼした変化を、開くたびに拡張から取り直して直す。
    // host の窓の列挙も含めて別スレッドで行い、表示を待たせない
    std::thread::spawn(crate::browser_tabs::request_refresh);
    STATE.with(|state| {
        let state = state.borrow();
        if state.workspaces_enabled
            && let Some(window) = state.window
        {
            let handle = window.0 as usize;
            crate::editor_workspaces::refresh_async(move || unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(handle as *mut _)),
                    WM_WORKSPACES_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            });
        }
    });
    let monitor = target_monitor();
    let (window, edit) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(ranking) = crate::quick_launch_history::Ranking::latest() {
            state.index.ranking = ranking;
        }
        state.owner = Some(owner);
        state.origin = origin;
        state.shown_monitor = Some(monitor);
        // `k ` の一覧は表示ごとに取り直す (State::process_snapshot)
        state.process_snapshot = None;
        state.session_snapshot = None;
        state.tabs_resend_requested = false;
        // Tab で列挙したサブフォルダ一覧もウィンドウを開くたびに捨てる
        path_browse::reset(&mut state);
        // 前回閉じたときの別名入力は持ち越さない (FR-9.30)
        state.alias_edit = None;
        state.action_menu = None;
        (state.window, state.edit)
    });
    let (Some(window), Some(edit)) = (window, edit) else {
        return Ok(());
    };
    let dpi = monitor_dpi(monitor);
    apply_dpi(window, dpi);
    // 前回の入力が残っているときは SetWindowTextW が同期で EN_CHANGE を送り、
    // update_results が走る。明示呼び出しを重ねると表示経路で 2 回走るので、
    // 前回も空 (EN_CHANGE が飛ばない) のときだけ明示的に行う。
    // STATE の借用外で呼ぶ。
    let had_text = unsafe { GetWindowTextLengthW(edit) } > 0;
    unsafe {
        let _ = SetWindowTextW(edit, w!(""));
    }
    if !had_text {
        STATE.with(update_results);
    }
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, true);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(edit));
    }
    Ok(())
}

/// `--selftest` 用の索引の内訳。候補が 0 件のとき、どの取り込みが
/// 効いていないかを 1 行で切り分けられるようにする。
pub fn index_counts() -> Vec<(&'static str, usize)> {
    STATE.with(|state| {
        let state = state.borrow();
        let index = &state.index;
        vec![
            ("entries", index.entries.len()),
            ("bookmarks", index.bookmarks.len()),
            ("history", index.history.len()),
            ("apps", index.apps.len()),
            ("windows", index.windows.len()),
            ("tabs", index.tabs.len()),
            ("azure", index.azure.len()),
        ]
    })
}

/// 実行対象の候補・元ウィンドウ・管理者実行の要求 (FR-9.8.4)・学習する入力と
/// 候補の組 (FR-9.5.4) を取り出す。
pub fn take_pending() -> Option<(Entry, Option<HWND>, bool, Option<String>)> {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let origin = state.origin;
        let elevated = std::mem::take(&mut state.pending_elevated);
        let pick = state.pending_pick.take();
        state
            .pending
            .take()
            .map(|entry| (entry, origin, elevated, pick))
    })
}

pub fn take_pending_add() -> Option<Entry> {
    STATE.with(|state| state.borrow_mut().pending_add.take())
}

fn ensure_window(owner: HWND) -> Result<()> {
    if STATE.with(|state| state.borrow().window.is_some()) {
        return Ok(());
    }
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let background_brush = CreateSolidBrush(BACKGROUND);
        let surface_brush = CreateSolidBrush(SURFACE);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            hbrBackground: background_brush,
            ..Default::default()
        };
        let _ = RegisterClassW(&class);

        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS_NAME,
            w!("Quick Launch - Waypoint"),
            WS_POPUP,
            0,
            0,
            WINDOW_WIDTH,
            360,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        )?;
        let edit = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            PADDING,
            PADDING,
            WINDOW_WIDTH - PADDING * 2,
            EDIT_HEIGHT,
            Some(window),
            Some(HMENU(EDIT_ID as *mut _)),
            Some(instance.into()),
            None,
        )?;
        let list = CreateWindowExW(
            Default::default(),
            w!("LISTBOX"),
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((LBS_NOTIFY | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS) as u32),
            PADDING,
            PADDING + EDIT_HEIGHT + PADDING,
            WINDOW_WIDTH - PADDING * 2,
            260,
            Some(window),
            Some(HMENU(LIST_ID as *mut _)),
            Some(instance.into()),
            None,
        )?;
        let _ = SetWindowTheme(edit, w!("DarkMode_Explorer"), PCWSTR::null());
        let _ = SetWindowTheme(list, w!("DarkMode_Explorer"), PCWSTR::null());
        layout::set_search_placeholder(edit);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.window = Some(window);
            state.edit = Some(edit);
            state.list = Some(list);
            state.owner = Some(owner);
            state.background_brush = Some(background_brush);
            state.surface_brush = Some(surface_brush);
        });
        apply_dpi(window, monitor_dpi(target_monitor()));
        apply_window_chrome(window);
    }
    Ok(())
}

/// Win32 から呼ばれる入口。
///
/// `extern "system"` は unwind できないため、中で panic すると
/// 「panic in a function that cannot unwind」で即 abort する
/// (GUI サブシステムでは stderr も出ないので無言で消える)。
/// 実際に RefCell の再入借用でこれを踏んだ。原因を潰したうえで、
/// 再発時に落ちないよう捕まえてログに残す。
extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled = std::panic::catch_unwind(|| dispatch(hwnd, message, wparam, lparam));
    match handled {
        Ok(result) => result,
        Err(_) => {
            // panic フックが既に詳細を記録している。ここでは
            // どのメッセージで落ちたかを補足する
            crate::panic_log::record(&format!(
                "quick launch window_proc panicked on message 0x{message:04x}; recovered"
            ));
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
    }
}
