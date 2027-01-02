//! Win32 メッセージ処理本体 (WndProc) 。

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, PostQuitMessage, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_HOTKEY,
    WM_LBUTTONUP, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_TIMER,
};

use crate::quick_launch;
use crate::quick_launch_history;
use crate::quick_launch_window::{self, WM_QUICK_LAUNCH_ADD_TO_FAVORITES, WM_QUICK_LAUNCH_EXECUTE};
use crate::shell;
use crate::trigger;

use super::actions::{
    add_entry_to_favorites, handle_dynamic_refreshed, open_settings, refresh_azure_status_async,
    refresh_dynamic, show_quick_launch, show_tray_menu,
};
use super::{
    AZURE_FULL_REFRESH_TIMER_ID, WM_AZURE_DEVOPS_REFRESHED, WM_DYNAMIC_REFRESHED,
    WM_OPEN_QUICK_LAUNCH, WM_RELOAD_CONFIG, WM_TRAY, refresh_azure_devops, reload, with_state,
};

/// Win32 から呼ばれる入口。
///
/// `extern "system"` は unwind できず、panic すると abort する。
/// ここが落ちると常駐部ごと消えてトレイアイコンも残らないため、
/// 捕まえてログに残し、既定処理へ流して動作を続ける。
pub(crate) extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match std::panic::catch_unwind(|| dispatch(hwnd, msg, wparam, lparam)) {
        Ok(result) => result,
        Err(_) => {
            crate::panic_log::record(&format!(
                "tray wnd_proc panicked on message 0x{msg:04x}; recovered"
            ));
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn dispatch(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = super::taskbar_created_msg();
    if taskbar_created != 0 && msg == taskbar_created {
        let _ = super::show_icon(hwnd);
        return LRESULT(0);
    }
    match msg {
        WM_TRAY => {
            let event = (lparam.0 as u32) & 0xffff;
            match event {
                WM_LBUTTONUP => show_quick_launch(hwnd),
                WM_RBUTTONUP => show_tray_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_OPEN_QUICK_LAUNCH => {
            show_quick_launch(hwnd);
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 as i32 == trigger::QUICK_LAUNCH_HOTKEY_ID => {
            show_quick_launch(hwnd);
            LRESULT(0)
        }
        WM_QUICK_LAUNCH_EXECUTE => {
            if let Some((entry, origin, elevated, pick)) = quick_launch_window::take_pending() {
                // 記録は次回以降の並び順にしか効かない。ディスク flush を待つと
                // そのまま「選んでから開くまで」の遅延になる (実測 18.8ms)
                quick_launch_history::record_async(&entry, pick);
                match entry.action {
                    quick_launch::Action::OpenFolder(mode) => {
                        let _ = shell::open(&entry.path, mode, origin);
                    }
                    // 前面化は検索窓を隠す前に完了している (queue_selected)。
                    quick_launch::Action::FocusWindow(_)
                    | quick_launch::Action::FocusAliasedWindow(_) => {}
                    quick_launch::Action::FocusBrowserTab(target) => {
                        if !crate::browser_tabs::request_focus(&target)
                            && !target.focus_only
                            && !target.url.is_empty()
                        {
                            let _ = shell::open_url(&target.url);
                        }
                    }
                    quick_launch::Action::OpenUrl(url) => {
                        let _ = shell::open_url(&url);
                    }
                    // 昇格要求 (Ctrl+Alt+Enter) が立つのはこの 2 種だけ
                    // (queue_selected_elevated で絞っている、FR-9.8.4)
                    quick_launch::Action::OpenWithDefaultHandler
                    | quick_launch::Action::LaunchApp => {
                        let _ = if elevated {
                            shell::run_as_admin(&entry.path)
                        } else {
                            shell::open_shell_item(&entry.path)
                        };
                    }
                    quick_launch::Action::OpenInTerminal => {
                        let _ = shell::open_terminal(&entry.path);
                    }
                    quick_launch::Action::OpenEditorWorkspace(editor, uri, is_file) => {
                        let _ = shell::open_editor_workspace(editor, &uri, is_file);
                    }
                    quick_launch::Action::OpenInEditor(command) => {
                        let _ = shell::open_editor(&command, &entry.path);
                    }
                    quick_launch::Action::OpenClaudeCode(session_name) => {
                        let _ = shell::open_claude_code(&entry.path, session_name.as_deref());
                    }
                    quick_launch::Action::OpenCodex => {
                        let _ = shell::open_codex(&entry.path);
                    }
                    quick_launch::Action::ResumeAgentSession(agent, id) => {
                        let _ = shell::resume_agent_session(&entry.path, agent, &id);
                    }
                    // ReplaceQuery / AzureLiveWorkItemSearch / AzureLivePullRequestSearch /
                    // AzureLivePipelineSearch はウィンドウを閉じずに Quick Launch
                    // 側で完結する (queue_selected 参照)。ここへは実行対象として来ない
                    quick_launch::Action::ReplaceQuery(_)
                    | quick_launch::Action::MenuOperation(_)
                    | quick_launch::Action::AzureLiveWorkItemSearch { .. }
                    | quick_launch::Action::AzureLivePullRequestSearch { .. }
                    | quick_launch::Action::AzureLivePipelineSearch { .. } => {}
                    quick_launch::Action::OpenSettings => {
                        open_settings(None);
                    }
                    quick_launch::Action::OpenBookmarkEditor => {
                        open_settings(Some(crate::bookmark_editor::SETTINGS_ARGUMENT));
                    }
                    quick_launch::Action::OpenHelp => {
                        let _ = crate::help::open();
                    }
                    quick_launch::Action::OpenWindowsSetting => {
                        let _ = shell::open_windows_setting(&entry.path);
                    }
                    quick_launch::Action::OpenTabSetupGuide => {
                        let _ = crate::browser_tabs::open_setup_guide();
                    }
                    quick_launch::Action::CopyResult => {
                        let _ = crate::clipboard::set_text(hwnd, &entry.path);
                    }
                    // URL は候補の組み立て時に確定済み (FR-9.21)
                    quick_launch::Action::WebSearch => {
                        let _ = shell::open_shell_item(&entry.path);
                    }
                    quick_launch::Action::AzureOptimize => {
                        let settings = with_state(|state| {
                            state.borrow().as_ref().map(|state| {
                                state.config.settings.quick_launch.azure_devops.clone()
                            })
                        });
                        if let Some(settings) = settings {
                            let _ = crate::azure_devops::optimize_async(
                                settings,
                                hwnd,
                                super::WM_AZURE_OPTIMIZED,
                            );
                        }
                    }
                    // 確認なしで即時終了する (FR-9.15.2)。失敗 (UIPI 等) は
                    // FR-9.4 のネットワークパス確認と同じく黙って無視する
                    quick_launch::Action::KillProcess(process) => {
                        crate::process::kill(process);
                    }
                }
            }
            // Quick Launch は Esc・フォーカス喪失でもこのメッセージを送る。
            // 実行した場合だけに限定すると、キャンセル後の `w ` が古いままになる。
            refresh_dynamic(hwnd);
            LRESULT(0)
        }
        WM_QUICK_LAUNCH_ADD_TO_FAVORITES => {
            if let Some(entry) = quick_launch_window::take_pending_add() {
                add_entry_to_favorites(hwnd, entry);
            }
            LRESULT(0)
        }
        WM_RELOAD_CONFIG => {
            reload(hwnd);
            LRESULT(0)
        }
        super::WM_AZURE_OPTIMIZED => {
            if let Some((saved, message)) = crate::azure_devops::take_optimization_result() {
                if saved {
                    reload(hwnd);
                }
                super::notifications::show_optimization_result(hwnd, saved, &message);
            }
            LRESULT(0)
        }
        WM_AZURE_DEVOPS_REFRESHED => {
            if let Some(reply) = crate::azure_devops::take_refresh_reply() {
                let settings_changed = with_state(|state| {
                    let state = state.borrow();
                    let Some(state) = state.as_ref() else {
                        return false;
                    };
                    let Some(candidates) =
                        reply.into_candidates_for(&state.config.settings.quick_launch.azure_devops)
                    else {
                        return true;
                    };
                    match candidates {
                        Ok(built) => {
                            quick_launch_window::configure_azure(&state.config, built);
                        }
                        Err(error) => crate::panic_log::record(&format!(
                            "azure devops: candidate refresh failed: {error}"
                        )),
                    }
                    false
                });
                // 実行中に届いた手動の更新・設定変更もここで取り直す
                if settings_changed || crate::azure_devops::forced_refresh_pending() {
                    // 設定リロード時の同期要求が旧同期の再入ガードに弾かれているため、
                    // ガード解除後のここで現在設定を使って取り直す。
                    refresh_azure_devops(hwnd);
                }
            }
            refresh_azure_status_async();
            LRESULT(0)
        }
        WM_DYNAMIC_REFRESHED => {
            handle_dynamic_refreshed();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == AZURE_FULL_REFRESH_TIMER_ID => {
            refresh_azure_devops(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == super::prune::PRUNE_TIMER_ID => {
            super::prune::scan_async(hwnd);
            LRESULT(0)
        }
        super::WM_INDEX_BUILT => {
            super::index_build::apply(hwnd);
            LRESULT(0)
        }
        super::prune::WM_MISSING_ITEMS_FOUND => {
            super::prune::apply_missing(hwnd);
            LRESULT(0)
        }
        WM_COPYDATA => {
            if lparam.0 == 0 {
                return LRESULT(0);
            }
            let handled = unsafe {
                let copy_data =
                    &*(lparam.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if copy_data.dwData == crate::browser_tabs::SNAPSHOT_COPYDATA
                    && !copy_data.lpData.is_null()
                    && copy_data.cbData > 0
                    && copy_data.cbData as usize <= crate::browser_tabs::MAX_SNAPSHOT_BYTES
                {
                    // Native Messaging host はこのハンドラから戻ると送信バッファを解放する。
                    // 先に JSON をコピーし、Quick Launch のキャッシュ更新はそのコピーだけで行う。
                    let bytes = std::slice::from_raw_parts(
                        copy_data.lpData.cast::<u8>(),
                        copy_data.cbData as usize,
                    );
                    if let Some((browser, tabs)) = crate::browser_tabs::parse_snapshot(bytes) {
                        let source =
                            crate::window_instance::WindowInstance::read(wparam.0 as isize);
                        quick_launch_window::replace_browser_tabs(browser, source, tabs);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            LRESULT(isize::from(handled))
        }
        // ダーク / ライトの切り替えで Quick Launch のアイコンを引き直す。
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            if msg == WM_THEMECHANGED || (wparam.0 == 0 && is_immersive_color_set(lparam)) {
                crate::icon::clear_cache();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COMMAND => LRESULT(0),
        WM_DESTROY => {
            // ウィンドウハンドルが有効なうちにトレイアイコンを外す。
            super::remove(hwnd);
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(crate) fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

/// `WM_SETTINGCHANGE` の lParam がテーマ変更 (`"ImmersiveColorSet"`) を
/// 指しているか。
///
/// lParam は変更されたセクション名を指す UTF-16 文字列 (無い場合は NULL)。
/// ダーク / ライトの切り替えはこの名前で通知される。他の設定変更でも同じ
/// メッセージが飛ぶため、名前を見ないと無関係な変更でメニューを組み直す
/// ことになる。
fn is_immersive_color_set(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    // 送り元は別プロセスだが、文字列は共有される形で渡る (Win32 の規約)。
    // NUL 終端までを読む。長さが妥当な範囲に収まらなければ弾く。
    let ptr = lparam.0 as *const u16;
    if !ptr.is_aligned() {
        return false;
    }
    let mut len = 0usize;
    // "ImmersiveColorSet" は 17 文字。想定より長ければ別の通知なので
    // 途中で打ち切ってよい (全体を読み切る必要が無い)。
    const MAX: usize = 32;
    unsafe {
        while len < MAX && *ptr.add(len) != 0 {
            len += 1;
        }
        if len == 0 || len >= MAX {
            return false;
        }
        let name = std::slice::from_raw_parts(ptr, len);
        String::from_utf16_lossy(name) == "ImmersiveColorSet"
    }
}

#[cfg(test)]
mod tests {
    use super::is_immersive_color_set;
    use windows::Win32::Foundation::LPARAM;

    /// UTF-16 の NUL 終端文字列を作り、その先頭を指す LPARAM を返す。
    /// バッファは呼び出し側が保持し続ける必要がある (寿命を借用で縛る)。
    fn lparam_for(buffer: &[u16]) -> LPARAM {
        LPARAM(buffer.as_ptr() as isize)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    #[test]
    fn immersive_color_set_is_recognized() {
        let buffer = wide("ImmersiveColorSet");
        assert!(is_immersive_color_set(lparam_for(&buffer)));
    }

    /// テーマ以外の通知では組み直さない。これが効かないと、無関係な設定変更
    /// のたびにアイコンキャッシュ破棄とメニュー再構築 (実測 15ms) が走る。
    #[test]
    fn other_sections_are_ignored() {
        for name in ["Environment", "Policy", "intl", "WindowsThemeElement"] {
            let buffer = wide(name);
            assert!(
                !is_immersive_color_set(lparam_for(&buffer)),
                "{name} を誤ってテーマ変更として扱っている"
            );
        }
    }

    /// lParam は NULL のことがある (セクション名を伴わない通知)。
    #[test]
    fn null_lparam_is_ignored() {
        assert!(!is_immersive_color_set(LPARAM(0)));
    }

    /// 空文字列と、想定より長い文字列は弾く (打ち切り条件の確認)。
    #[test]
    fn empty_and_overlong_names_are_ignored() {
        let empty = wide("");
        assert!(!is_immersive_color_set(lparam_for(&empty)));

        let overlong = wide(&"A".repeat(64));
        assert!(!is_immersive_color_set(lparam_for(&overlong)));
    }

    /// 前方一致では通さない (`ImmersiveColorSetting` のような別名を弾く)。
    #[test]
    fn prefix_match_is_not_enough() {
        let buffer = wide("ImmersiveColorSetting");
        assert!(!is_immersive_color_set(lparam_for(&buffer)));
    }

    #[test]
    fn unaligned_lparam_is_ignored() {
        let buffer = wide("ImmersiveColorSet");
        let unaligned = LPARAM(buffer.as_ptr() as isize + 1);
        assert!(!is_immersive_color_set(unaligned));
    }

    #[test]
    fn copydata_null_lparam_returns_zero() {
        use super::dispatch;
        use windows::Win32::Foundation::{HWND, LRESULT, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::WM_COPYDATA;

        assert_eq!(
            dispatch(HWND::default(), WM_COPYDATA, WPARAM(0), LPARAM(0)),
            LRESULT(0)
        );
    }
}
