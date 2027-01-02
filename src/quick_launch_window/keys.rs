//! 子コントロール宛てのキー入力。

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_SYSKEYDOWN};

use super::azure_live::{AzureLiveSearchStart, start_azure_live_search_for_query};
use super::input::{
    self, add_selected_to_favorites, close_selected_window, copy_selected_branch,
    copy_selected_path, delete_word_before_cursor, first_selectable_row, hide_window,
    last_selectable_row, move_selection, queue_selected, queue_selected_elevated,
    reveal_selected_in_explorer, select_at,
};
use super::search::{self, update_results};
use super::{STATE, action_menu, alias_edit, path_browse};

/// `Ctrl+C` を候補パスのコピーとして扱ってよいか。
///
/// リスト側なら常に扱う。Edit 側は検索語を選択していないときだけ扱い、
/// 選択があるときは Edit 本来のテキストコピーへ譲る。
fn copy_path_shortcut_applies(hwnd: HWND) -> bool {
    let (edit, list) = STATE.with(|state| {
        let state = state.borrow();
        (state.edit, state.list)
    });
    if Some(hwnd) == list {
        return true;
    }
    Some(hwnd) == edit && !input::edit_has_selection(hwnd)
}

/// 修飾キーの状態から「Alt なしの Ctrl 操作か」を判定する。
/// AltGr (`LControl + RMenu`) 入力の文字 (`€` / `ć` 等) を横取りしない (#306)。
pub(super) fn is_ctrl_without_alt(ctrl_down: bool, alt_down: bool) -> bool {
    ctrl_down && !alt_down
}

/// `lParam` の第 30 ビット (直前の押下状態) が立っているか (キーリピート判定: #314)。
pub(super) fn is_key_repeat(lparam: isize) -> bool {
    (lparam & (1 << 30)) != 0
}

/// Quick Launch の子コントロール宛てキーを通常の DispatchMessage より先に扱う。
pub fn handle_message(message: &windows::Win32::UI::WindowsAndMessaging::MSG) -> bool {
    let belongs_to_quick_launch = STATE.with(|state| {
        let state = state.borrow();
        Some(message.hwnd) == state.edit || Some(message.hwnd) == state.list
    });
    if !belongs_to_quick_launch {
        return false;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    let ctrl_only = is_ctrl_without_alt(ctrl, alt);
    let repeat = is_key_repeat(message.lParam.0);
    // Alt 併用のキーは WM_KEYDOWN ではなく WM_SYSKEYDOWN で届く。
    // f モードのフィルタ切替 (Alt+C/W/R) だけここで拾い、素通しすると
    // Windows がメニューアクセラレータとして扱いビープ音を鳴らすのを防ぐ。
    if message.message == WM_SYSKEYDOWN {
        let flag = match message.wParam.0 as u32 {
            0x43 => crate::everything::MATCH_CASE,       // Alt+C
            0x57 => crate::everything::MATCH_WHOLE_WORD, // Alt+W
            0x52 => crate::everything::REGEX,            // Alt+R
            _ => return false,
        };
        if repeat {
            return STATE.with(|state| state.borrow().everything_active);
        }
        return toggle_everything_flag(flag);
    }
    if message.message != WM_KEYDOWN {
        return false;
    }
    // 操作一覧 (FR-9.33) の間は、一覧の操作と絞り込みの入力だけを通す
    if action_menu::is_active() {
        match message.wParam.0 as u32 {
            0x0d => action_menu::run(),
            0x1b => {
                action_menu::close();
            }
            0x4B if ctrl_only => {
                if !repeat {
                    action_menu::close();
                }
            }
            0x26 => move_selection(-1),
            0x28 => move_selection(1),
            0x21 => move_selection(-10),
            0x22 => move_selection(10),
            // Tab と F2 は開く前の候補向けの操作なので、ここでは捨てる
            0x09 | 0x71 => {}
            0x08 if ctrl_only => {
                if let Some(edit) = STATE.with(|state| state.borrow().edit) {
                    delete_word_before_cursor(edit);
                }
            }
            _ => return false,
        }
        return true;
    }
    // 別名入力中 (FR-9.30) は Enter / Esc だけを奪い、他の候補操作を止める
    if alias_edit::is_active() {
        match message.wParam.0 as u32 {
            0x0d => alias_edit::commit(),
            0x1b => alias_edit::cancel(),
            // 一覧は対象の 1 行だけなので、選択移動・Tab・F2 の再押下は捨てる
            0x26 | 0x28 | 0x21 | 0x22 | 0x09 | 0x71 => {}
            0x08 if ctrl_only => {
                if let Some(edit) = STATE.with(|state| state.borrow().edit) {
                    delete_word_before_cursor(edit);
                }
            }
            // Ctrl+C / Ctrl+E / Ctrl+W などは候補操作へ回さず入力欄に任せる
            _ => return false,
        }
        return true;
    }
    match message.wParam.0 as u32 {
        // Ctrl+K: 選択中の候補の操作一覧を開く (FR-9.33)
        0x4B if ctrl_only => {
            if !repeat {
                action_menu::begin();
            }
        }
        // F2: 選択中の候補に別名を付ける (FR-9.30)
        0x71 => alias_edit::begin(),
        // Esc
        0x1b => {
            let (window, owner) = STATE.with(|state| {
                let state = state.borrow();
                (state.window, state.owner)
            });
            hide_window(window, owner);
        }
        // Tab / Shift+Tab: パスの補完・階層移動、フォルダ候補への潜り (FR-9.25 / FR-9.26)
        0x09 => path_browse::on_tab(),
        0x26 => move_selection(-1),
        0x28 => move_selection(1),
        // 見出し行 (区分見出し) は選択対象外。results.len() を直接使うと
        // 見出しの数だけ結果がずれる不具合になる (実測で End が最終項目
        // 手前に着地した)。first/last_selectable_row で行番号ベースに揃える。
        //
        // Edit にフォーカスがある間はネイティブの行頭/行末カーソル移動を
        // 奪わないよう、リスト側で押されたときだけ扱う。
        0x24 if Some(message.hwnd) == STATE.with(|state| state.borrow().list) => {
            let (list, rows) = STATE.with(|state| {
                let state = state.borrow();
                (state.list, state.rows.clone())
            });
            if let Some(row) = first_selectable_row(&rows) {
                select_at(list, row);
            }
        }
        0x23 if Some(message.hwnd) == STATE.with(|state| state.borrow().list) => {
            let (list, rows) = STATE.with(|state| {
                let state = state.borrow();
                (state.list, state.rows.clone())
            });
            if let Some(row) = last_selectable_row(&rows) {
                select_at(list, row);
            }
        }
        0x21 => move_selection(-10),
        0x22 => move_selection(10),
        // Ctrl+Alt+Enter: 管理者として実行する (FR-9.8.4)。Ctrl+Shift+Enter
        // (お気に入り昇格) と Ctrl+Enter (Azure ライブ検索) より先に判定する。
        // 後ろに置くと Ctrl 単独の条件に食われて到達しない
        0x0d if ctrl && alt => {
            queue_selected_elevated();
        }
        0x0d if ctrl_only && shift => {
            if !repeat {
                add_selected_to_favorites();
            }
        }
        0x0d if ctrl_only => {
            // `read_text` は Win32 呼び出しなので STATE の借用外で読む (#314)
            let edit = STATE.with(|state| state.borrow().edit);
            let query = edit.map(input::read_text).unwrap_or_default();
            match STATE.with(|state| start_azure_live_search_for_query(state, &query)) {
                AzureLiveSearchStart::NotApplicable => queue_selected(),
                AzureLiveSearchStart::Started | AzureLiveSearchStart::Suppressed(_) => {}
            }
        }
        0x0d => queue_selected(),
        // Ctrl+Shift+C: PR の source branch をコピーする。Ctrl+C の URL / パス
        // コピーと役割を分け、PR を作業ブランチへ移る操作を 1 手にする。
        0x43 if ctrl_only && shift && copy_path_shortcut_applies(message.hwnd) => {
            copy_selected_branch();
        }
        // Ctrl+C: 選択中候補のパスをクリップボードへコピーする。
        // 通常は Edit にフォーカスを置いたまま上下キーで候補を選ぶため、
        // リスト側限定にすると事実上到達しない。Edit 側でも扱うが、
        // テキストが選択されているときは通常のコピーへ譲る。
        0x43 if ctrl_only && copy_path_shortcut_applies(message.hwnd) => {
            copy_selected_path();
        }
        // Ctrl+E: 選択中候補をエクスプローラーで開き、対象を選択状態にする。
        0x45 if ctrl_only => {
            reveal_selected_in_explorer();
        }
        // Ctrl+W: 選択中のウィンドウ候補の実ウィンドウを閉じる (FR-9.8.5)
        0x57 if ctrl_only => {
            if !repeat {
                close_selected_window();
            }
        }
        0x08 if ctrl_only => {
            let edit = STATE.with(|state| state.borrow().edit);
            let Some(edit) = edit else {
                return false;
            };
            delete_word_before_cursor(edit);
        }
        _ => return false,
    }
    true
}

/// `f ` モード中だけ有効な Everything 検索フラグの切替。
/// モード外では何もしない (Alt+C 等を他モードで押しても無反応)。
/// 切替後は同じクエリを新しいフラグで即座に再送する。
fn toggle_everything_flag(flag: u32) -> bool {
    let in_everything_mode = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state.everything_active {
            return false;
        }
        state.everything_flags ^= flag;
        true
    });
    if !in_everything_mode {
        return false;
    }
    STATE.with(|state| {
        let (window, dpi) = {
            let state = state.borrow();
            (state.window, state.dpi)
        };
        if let Some(window) = window {
            super::dispatch::layout_edit(window);
        }
        search::invalidate_search_bar(window, dpi);
        update_results(state);
    });
    true
}
