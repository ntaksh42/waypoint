//! テキスト編集・リスト選択・実行系の操作。

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, LB_GETCURSEL, LB_SETCURSEL, PostMessageW, SW_HIDE,
    SetWindowTextW, ShowWindow, WM_CLOSE,
};
use windows::core::{HSTRING, w};

use super::search::invalidate_search_bar;
use super::{RowKind, STATE, WM_QUICK_LAUNCH_EXECUTE};
use crate::config::OpenMode;
use crate::quick_launch::{Action, Entry};

pub(super) fn read_text(hwnd: HWND) -> String {
    unsafe {
        let length = GetWindowTextLengthW(hwnd);
        let mut text = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut text);
        String::from_utf16_lossy(&text[..copied as usize])
    }
}

/// カーソル直前の単語の開始位置を返す。
/// 「単語」は空白の連続とそれ以外の連続の境界で区切る単純な定義。
pub(super) fn word_start_before(text: &[u16], cursor: usize) -> usize {
    let mut start = cursor;
    while start > 0 && text[start - 1] == b' ' as u16 {
        start -= 1;
    }
    while start > 0 && text[start - 1] != b' ' as u16 {
        start -= 1;
    }
    start
}

/// Edit のカーソルを `position` (UTF-16 単位) に置く。
pub(super) fn place_cursor(edit: HWND, position: usize) {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            edit,
            EM_SETSEL,
            Some(WPARAM(position)),
            Some(LPARAM(position as isize)),
        );
    }
}

/// Edit の選択範囲 (開始, 終了) を文字単位で返す。
fn selection_range(edit: HWND) -> (u32, u32) {
    let mut sel_start = 0u32;
    let mut sel_end = 0u32;
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            edit,
            EM_GETSEL,
            Some(WPARAM(&mut sel_start as *mut u32 as usize)),
            Some(LPARAM(&mut sel_end as *mut u32 as isize)),
        );
    }
    (sel_start, sel_end)
}

/// 検索ボックスでテキストが選択されているか。
///
/// 選択が無ければ `Ctrl+C` を候補パスのコピーへ回してよい (FR-9)。
/// 選択があるときに奪うと、打った検索語をコピーする通常操作が壊れる。
pub(super) fn edit_has_selection(edit: HWND) -> bool {
    let (start, end) = selection_range(edit);
    start != end
}

/// Ctrl+Backspace: カーソル直前の単語を削除する。
pub(super) fn delete_word_before_cursor(edit: HWND) {
    let text: Vec<u16> = read_text(edit).encode_utf16().collect();
    let (sel_start, sel_end) = selection_range(edit);
    let cursor = sel_start.min(sel_end) as usize;
    if cursor == 0 {
        return;
    }
    let start = word_start_before(&text, cursor);
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            edit,
            EM_SETSEL,
            Some(WPARAM(start)),
            Some(LPARAM(cursor as isize)),
        );
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            edit,
            EM_REPLACESEL,
            Some(WPARAM(1)),
            Some(LPARAM(w!("").as_ptr() as isize)),
        );
    }
}

/// リストボックスの選択位置を読む。
///
/// `SendMessageW` を呼ぶため、STATE を借用したまま渡さないこと。
/// 引数はハンドルだけを受け取る。
pub(super) fn current_selection(list: Option<HWND>) -> Option<usize> {
    let list = list?;
    let selected = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(list, LB_GETCURSEL, None, None).0
    };
    (selected >= 0).then_some(selected as usize)
}

pub(super) fn select_at(list: Option<HWND>, index: usize) {
    let Some(list) = list else {
        return;
    };
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            list,
            LB_SETCURSEL,
            Some(WPARAM(index)),
            None,
        );
    }
    // LB_SETCURSEL は LBN_SELCHANGE を送らないので、ヒント帯はここで更新する
    super::draw_footer::invalidate_footer();
}

/// 選択を相対移動する。借用は最初に済ませ、以降は Win32 のみ触る。
pub(super) fn move_selection(delta: isize) {
    let (list, rows) = STATE.with(|state| {
        let state = state.borrow();
        (state.list, state.rows.clone())
    });
    let current = current_selection(list).unwrap_or(0);
    let Some(next) = next_selectable_row(&rows, current, delta) else {
        return;
    };
    select_at(list, next);
}

/// `move_selection` の索引計算だけを取り出した純粋関数。区分見出し行は
/// 選択対象外なので、着地点がそれに重なったら同じ方向へさらに進めて
/// 次の項目行を探す (見出しが連続することはない前提)。
pub(super) fn next_selectable_row(rows: &[RowKind], current: usize, delta: isize) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    let step = if delta < 0 { -1isize } else { 1isize };
    let mut next = current.saturating_add_signed(delta).min(rows.len() - 1);
    while !matches!(rows.get(next), Some(RowKind::Item(_))) {
        let stepped = next.checked_add_signed(step)?;
        if stepped >= rows.len() {
            return None;
        }
        next = stepped;
    }
    Some(next)
}

/// Home キー: 先頭の選択可能な項目行。先頭が見出し行なら後方向へ探す
/// (`move_selection` と違い、常に先頭からの前進で確定させる)。
pub(super) fn first_selectable_row(rows: &[RowKind]) -> Option<usize> {
    rows.iter().position(|row| matches!(row, RowKind::Item(_)))
}

/// End キー: 末尾の選択可能な項目行。末尾が見出し行なら前方向へ探す。
pub(super) fn last_selectable_row(rows: &[RowKind]) -> Option<usize> {
    rows.iter().rposition(|row| matches!(row, RowKind::Item(_)))
}

/// `state.rows[row]` が指す項目行の `Entry` を返す。見出し・メッセージ行は `None`。
pub(super) fn entry_at_row(state: &super::State, row: usize) -> Option<Entry> {
    match state.rows.get(row)? {
        RowKind::Item(index) => state.results.get(*index).cloned(),
        RowKind::Header(_) | RowKind::Message => None,
    }
}

pub(super) fn queue_selected() {
    queue(None);
}

/// 選択中の候補を、action を差し替えて実行する (操作一覧、FR-9.33)。
pub(super) fn queue_selected_as(action: Action) {
    queue(Some(action));
}

fn queue(replacement: Option<Action>) {
    // LB_GETCURSEL は SendMessageW。借用の外で読んでおく
    let list = STATE.with(|state| state.borrow().list);
    let selected = current_selection(list);

    enum Selected {
        Refresh,
        Replace(HWND, String),
        Execute(Option<HWND>, Option<HWND>, Option<HWND>),
        LiveWorkItemSearch(crate::quick_launch::WorkItemFilter, String),
        LivePullRequestSearch(crate::quick_launch::PullRequestFilter, String),
        LivePipelineSearch(crate::quick_launch::PipelineFilter, String),
    }

    let selected = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut entry = selected.and_then(|row| entry_at_row(&state, row))?;
        if let Some(action) = replacement {
            entry.action = action;
        }
        if matches!(entry.action, Action::FocusWindow(_))
            && !state.index.aliases.live.is_empty()
            && state.previous_query.as_ref().is_some_and(|query| {
                state
                    .index
                    .aliases
                    .live
                    .window_selection_is_stale(&entry, query)
            })
        {
            state.index.prune_live_aliases();
            state.previous_query = None;
            return Some(Selected::Refresh);
        }
        if let Action::ReplaceQuery(query) = &entry.action {
            return state
                .edit
                .map(|edit| Selected::Replace(edit, query.clone()));
        }
        if let Action::AzureLiveWorkItemSearch { filter, query } = &entry.action {
            return Some(Selected::LiveWorkItemSearch(*filter, query.clone()));
        }
        if let Action::AzureLivePullRequestSearch { filter, query } = &entry.action {
            return Some(Selected::LivePullRequestSearch(*filter, query.clone()));
        }
        if let Action::AzureLivePipelineSearch { filter, query } = &entry.action {
            return Some(Selected::LivePipelineSearch(*filter, query.clone()));
        }
        if let Action::OpenFolder(mode) = &mut entry.action {
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let control = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            if shift {
                *mode = OpenMode::NewWindow;
            } else if control {
                *mode = OpenMode::Reuse;
            }
        }
        let focus_target = match &entry.action {
            Action::FocusWindow(hwnd) => Some(HWND(*hwnd as *mut _)),
            _ => None,
        };
        state.pending = Some(entry);
        Some(Selected::Execute(state.window, state.owner, focus_target))
    });
    match selected {
        Some(Selected::Refresh) => STATE.with(super::search::update_results),
        Some(Selected::Replace(edit, query)) => unsafe {
            let cursor = query.encode_utf16().count();
            let _ = SetWindowTextW(edit, &HSTRING::from(query));
            let _ = SetFocus(Some(edit));
            let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                edit,
                EM_SETSEL,
                Some(WPARAM(cursor)),
                Some(LPARAM(cursor as isize)),
            );
        },
        Some(Selected::Execute(window, owner, focus_target)) => {
            // 隠すと元のアプリが再び前面になる。検索窓が前面化権限を
            // 持つ間に対象へ渡し、通知待ちの間に権限を失わないようにする。
            if let Some(target) = focus_target {
                crate::shell::activate_window(target);
            }
            hide_window(window, owner);
        }
        Some(Selected::LiveWorkItemSearch(filter, query)) => {
            STATE.with(|state| {
                super::azure_live::start_azure_work_item_live_search(state, filter, &query)
            });
        }
        Some(Selected::LivePullRequestSearch(filter, query)) => {
            STATE.with(|state| {
                super::azure_live::start_azure_pull_request_live_search(state, filter, &query)
            });
        }
        Some(Selected::LivePipelineSearch(filter, query)) => {
            STATE.with(|state| {
                super::azure_live::start_azure_pipeline_live_search(state, filter, &query)
            });
        }
        None => {}
    }
}

/// 管理者として実行できる候補か (FR-9.8.4)。
///
/// パスを起動する 2 種だけ。フォルダは `Shift`/`Ctrl` を newWindow/reuse に
/// 使っており修飾が衝突するため外し、昇格の概念を持たない候補
/// (ウィンドウ・URL・内部コマンド) も外す。
pub(super) fn is_elevatable(action: &Action) -> bool {
    matches!(action, Action::LaunchApp | Action::OpenWithDefaultHandler)
}

/// `Ctrl+Alt+Enter`: 選択中の候補を管理者として実行する (FR-9.8.4)。
/// 昇格できるのはパスを起動する候補だけ。それ以外は旗を立てず、
/// 通常の Enter と同じ実行経路へ落とす。
pub(super) fn queue_selected_elevated() {
    let elevatable = STATE.with(|state| {
        let state = state.borrow();
        current_selection(state.list)
            .and_then(|row| entry_at_row(&state, row))
            .is_some_and(|entry| is_elevatable(&entry.action))
    });
    // 旗は必ずここで入れ替える。`queue_selected` は候補が無いときと
    // ReplaceQuery / Azure ライブ検索のとき `pending` を立てずに戻るため、
    // 立てたままだと `take_pending` に回収されず次の Enter まで残る。
    // 昇格対象を将来広げてもこの関数だけで筋が通るようにしておく。
    STATE.with(|state| state.borrow_mut().pending_elevated = elevatable);
    queue_selected();
}

/// 現在選択中の候補を複製して返す。`SendMessageW` を挟むため、
/// 呼び出し側は返り値を得てから STATE を再度借用すること。
pub(super) fn selected_entry() -> Option<Entry> {
    let list = STATE.with(|state| state.borrow().list);
    let selected = current_selection(list)?;
    STATE.with(|state| entry_at_row(&state.borrow(), selected))
}

/// `Ctrl+Shift+Enter`: 選択中の候補を config へ登録するよう常駐部へ
/// 依頼する。ウィンドウは閉じず、続けて他の候補も登録できるようにする。
pub(super) fn add_selected_to_favorites() {
    let Some(entry) = selected_entry() else {
        return;
    };
    if entry.to_item().is_none() {
        // ウィンドウ / URL 候補は登録対象外。無音で無視する
        // (FocusWindow・OpenUrl は config へ永続化できないため)
        return;
    }
    let owner = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.pending_add = Some(entry);
        state.owner
    });
    if let Some(owner) = owner {
        unsafe {
            let _ = PostMessageW(
                Some(owner),
                super::WM_QUICK_LAUNCH_ADD_TO_FAVORITES,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// `Ctrl+C`: 選択中候補のパスをクリップボードへコピーする。
pub(super) fn copy_selected_path() {
    let Some(entry) = selected_entry() else {
        return;
    };
    // 計算結果は Enter と同じく、コピーして閉じる (FR-9.32)
    if entry.action == Action::CopyResult {
        queue_selected();
        return;
    }
    if entry.path.is_empty() || crate::clipboard::set_text(&entry.path).is_err() {
        return;
    }
    STATE.with(|state| {
        let (window, dpi) = {
            let mut state = state.borrow_mut();
            state.copy_feedback = true;
            (state.window, state.dpi)
        };
        invalidate_search_bar(window, dpi);
    });
}

/// `Ctrl+Shift+C`: PR 候補の source branch をクリップボードへコピーする。
/// フォルダの Git branch 表示にも使うフィールドだが、URL を持つ候補だけに限定し、
/// 通常の `Ctrl+C`（URL / パスコピー）の意味を変えない。
pub(super) fn copy_selected_branch() {
    let Some(entry) = selected_entry() else {
        return;
    };
    let Some(branch) = entry.branch.filter(|branch| !branch.is_empty()) else {
        return;
    };
    if crate::clipboard::set_text(&branch).is_err() {
        return;
    }
    STATE.with(|state| {
        let (window, dpi) = {
            let mut state = state.borrow_mut();
            state.copy_feedback = true;
            (state.window, state.dpi)
        };
        invalidate_search_bar(window, dpi);
    });
}

/// `Ctrl+E`: 選択中候補をエクスプローラーで開き、対象を選択状態にする。
pub(super) fn reveal_selected_in_explorer() {
    let Some(entry) = selected_entry() else {
        return;
    };
    if entry.path.is_empty()
        || matches!(&entry.action, Action::OpenEditorWorkspace(_, uri, _) if uri.starts_with("vscode-remote://"))
    {
        return;
    }
    let (window, owner) = STATE.with(|state| {
        let state = state.borrow();
        (state.window, state.owner)
    });
    hide_window(window, owner);
    let _ = crate::shell::reveal_in_explorer(&entry.path);
}

/// `Ctrl+W`: 選択中の Current Windows 候補の実ウィンドウへ `WM_CLOSE` を送る
/// (FR-9.8.5)。候補は索引と一覧から外し、検索画面は開いたまま選択位置を保つ。
/// ウィンドウ以外の候補は無音で無視する。
pub(super) fn close_selected_window() {
    let list = STATE.with(|state| state.borrow().list);
    let Some(row) = current_selection(list) else {
        return;
    };
    let Some(entry) = STATE.with(|state| entry_at_row(&state.borrow(), row)) else {
        return;
    };
    let Action::FocusWindow(hwnd) = entry.action else {
        return;
    };
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.index.remove_window(hwnd);
        // 絞り込み再検索は前回の `results` を母集団にするため、閉じた候補が
        // 残らないよう全候補への再検索へ落とす
        state.previous_query = None;
    });
    STATE.with(super::search::update_results);
    let (list, rows) = STATE.with(|state| {
        let state = state.borrow();
        (state.list, state.rows.clone())
    });
    let target = (row..rows.len())
        .find(|&i| matches!(rows[i], RowKind::Item(_)))
        .or_else(|| last_selectable_row(&rows));
    if let Some(target) = target {
        select_at(list, target);
    }
}

/// ウィンドウを閉じ、`owner` (常駐部) へ `WM_QUICK_LAUNCH_EXECUTE` を通知する。
///
/// 実行 (Enter) 以外の経路 (Esc・フォーカス喪失・×ボタン) でも同じ通知を
/// 送ることで、`refresh_dynamic` (Recent/Frequent Folders・開いている
/// ウィンドウの再列挙) を必ず走らせる。`take_pending()` は実行時にしか
/// `pending` が立たないため、キャンセル経路では何も実行せず素通りする。
pub(super) fn hide_window(window: Option<HWND>, owner: Option<HWND>) {
    if let Some(window) = window {
        unsafe {
            let _ = ShowWindow(window, SW_HIDE);
        }
    }
    if let Some(owner) = owner {
        unsafe {
            let _ = PostMessageW(Some(owner), WM_QUICK_LAUNCH_EXECUTE, WPARAM(0), LPARAM(0));
        }
    }
}
