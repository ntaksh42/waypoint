//! `Ctrl+K` の操作一覧 (FR-9.33)。
//!
//! 別名入力 (`alias_edit`) と同じく、専用のウィンドウは作らず検索欄と一覧を
//! 借りる。開いている間の検索欄は操作の絞り込みに使う。閉じるときは検索を
//! やり直さず、開く前の一覧をそのまま戻す (Everything や Azure のライブ検索の
//! 結果は、検索し直すと同期では戻らないため)。

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;
use windows::core::HSTRING;

use super::azure_live::{CombinedLiveSearch, LiveSearchKind};
use super::list::{build_rows, populate_list, with_message};
use super::operations::{MenuItem, operations, replaced_action};
use super::{RowKind, STATE, State};
use crate::quick_launch::{Action, Entry, Operation};

/// 開く前の一覧。
struct Saved {
    query: String,
    results: Vec<Entry>,
    rows: Vec<RowKind>,
    selected_row: usize,
    empty_message: Option<String>,
    highlight_term: String,
    badge: Option<&'static str>,
    everything_active: bool,
    azure_live_shown: bool,
    azure_work_items_active: bool,
    azure_pull_requests_live_active: bool,
    azure_pipelines_live_active: bool,
    azure_live_combined: Option<CombinedLiveSearch>,
}

/// 操作一覧の状態。
pub(in crate::quick_launch_window) struct ActionMenu {
    target: Entry,
    items: Vec<MenuItem>,
    saved: Saved,
    /// 検索欄を戻している間は、`EN_CHANGE` で一覧を組み直さない。
    closing: bool,
    /// 操作一覧中に届いた Azure Live 検索の応答 ID。閉じるまで取り出さない (#309)。
    deferred_azure: Vec<(LiveSearchKind, u32)>,
}

pub(super) fn is_active() -> bool {
    STATE.with(|state| state.borrow().action_menu.is_some())
}

/// 操作一覧が開いている間に届いた Azure Live 検索の応答を保留する (#309)。
/// 保存済みの実行中要求に一致しない応答なら `false` を返し、通常処理へ流す。
pub(super) fn defer_azure_reply(kind: LiveSearchKind, reply_id: u32) -> bool {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let expected = match kind {
            LiveSearchKind::WorkItems => state.azure_work_item_reply_id,
            LiveSearchKind::PullRequests => state.azure_pull_request_reply_id,
            LiveSearchKind::Pipelines => state.azure_pipeline_reply_id,
        };
        let Some(menu) = state.action_menu.as_mut() else {
            return false;
        };
        let active = match kind {
            LiveSearchKind::WorkItems => menu.saved.azure_work_items_active,
            LiveSearchKind::PullRequests => menu.saved.azure_pull_requests_live_active,
            LiveSearchKind::Pipelines => menu.saved.azure_pipelines_live_active,
        };
        if !active || expected != reply_id {
            return false;
        }
        if !menu.deferred_azure.contains(&(kind, reply_id)) {
            menu.deferred_azure.push((kind, reply_id));
        }
        true
    })
}

fn replay_deferred_azure(deferred: Vec<(LiveSearchKind, u32)>) {
    for (kind, reply_id) in deferred {
        match kind {
            LiveSearchKind::WorkItems => {
                super::azure_live::handle_azure_work_item_results(reply_id)
            }
            LiveSearchKind::PullRequests => {
                super::azure_live::handle_azure_pull_request_results(reply_id)
            }
            LiveSearchKind::Pipelines => super::azure_live::handle_azure_pipeline_results(reply_id),
        }
    }
}

/// `Ctrl+K`: 選択中の候補の操作一覧を開く。
pub(super) fn begin() {
    if is_active() || super::alias_edit::is_active() {
        return;
    }
    let (Some(edit), list) = STATE.with(|state| {
        let state = state.borrow();
        (state.edit, state.list)
    }) else {
        return;
    };
    let Some(selected_row) = super::input::current_selection(list) else {
        return;
    };
    let query = super::input::read_text(edit);
    let opened = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(target) = super::input::entry_at_row(&state, selected_row) else {
            return false;
        };
        let can_browse = crate::quick_launch::prefix_badge(&query).is_none()
            && crate::quick_launch::normalize_path_input(&query).is_none();
        let saved = Saved {
            query: query.clone(),
            results: state.results.clone(),
            rows: state.rows.clone(),
            selected_row,
            empty_message: state.empty_message.clone(),
            highlight_term: state.highlight_term.clone(),
            badge: state.badge,
            everything_active: state.everything_active,
            azure_live_shown: state.azure_live_shown,
            azure_work_items_active: state.azure_work_items_active,
            azure_pull_requests_live_active: state.azure_pull_requests_live_active,
            azure_pipelines_live_active: state.azure_pipelines_live_active,
            azure_live_combined: state.azure_live_combined.take(),
        };
        state.action_menu = Some(ActionMenu {
            items: operations(&target, can_browse),
            target,
            saved,
            closing: false,
            deferred_azure: Vec::new(),
        });
        // 開いている間に届く非同期の応答と Tab の保留で、一覧を上書きさせない
        // (Azure の実行状態は Saved に退避し、閉じるときに戻す: #309)
        super::azure_live::invalidate_azure_live_searches(&mut state);
        state.everything_active = false;
        state.path_tab_pending = None;
        state.previous_query = None;
        // コピー直後の COPIED バッジを ACTIONS へ切り替える (#310)
        state.copy_feedback = false;
        true
    });
    if !opened {
        return;
    }
    // 借用の外で書き換える。EN_CHANGE が同期で届き、`render` が走る
    set_text(edit, "");
    STATE.with(render);
}

/// 開いている間の一覧を組み直す。開いていれば `true` を返し、通常の検索を止める。
pub(super) fn render(state: &RefCell<State>) -> bool {
    let edit = state.borrow().edit;
    let filter = edit.map(super::input::read_text).unwrap_or_default();
    let (list, labels, rows, window, dpi) = {
        let mut state = state.borrow_mut();
        let Some(menu) = &state.action_menu else {
            return false;
        };
        if menu.closing {
            return true;
        }
        let terms: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let results: Vec<Entry> = menu
            .items
            .iter()
            .filter(|(_, label, _)| {
                let label = label.to_lowercase();
                terms.iter().all(|term| label.contains(term))
            })
            .map(|(operation, label, key)| Entry {
                name: (*label).to_string(),
                breadcrumb: (*key).to_string(),
                path: String::new(),
                action: Action::MenuOperation(*operation),
                branch: None,
                azure: None,
            })
            .collect();
        let message = if results.is_empty() {
            "No matching action. Esc: back".to_string()
        } else {
            format!(
                "Actions for \"{}\". Enter: run, Esc: back",
                menu.target.name
            )
        };
        let (labels, rows) = build_rows(&results, &[]);
        let (labels, rows) = with_message(labels, rows, Some(&message));
        state.results = results;
        state.rows = rows.clone();
        state.empty_message = Some(message);
        state.highlight_term = filter;
        state.badge = Some("ACTIONS");
        (state.list, labels, rows, state.window, state.dpi)
    };
    if let Some(list) = list {
        populate_list(list, &labels, &rows);
    }
    super::search::invalidate_search_bar(window, dpi);
    true
}

/// 一覧を閉じて開く前の検索結果へ戻る。戻した対象の候補を返す。
pub(super) fn close() -> Option<Entry> {
    let (target, deferred) = close_inner()?;
    replay_deferred_azure(deferred);
    Some(target)
}

fn close_inner() -> Option<(Entry, Vec<(LiveSearchKind, u32)>)> {
    let (edit, query) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let menu = state.action_menu.as_mut()?;
        menu.closing = true;
        let query = menu.saved.query.clone();
        Some((state.edit?, query))
    })?;
    set_text(edit, &query);
    let (target, deferred, list, labels, rows, selected_row, window, dpi) =
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let ActionMenu {
                target,
                saved,
                deferred_azure,
                ..
            } = state.action_menu.take()?;
            let labels = labels_for(&saved);
            state.results = saved.results;
            state.rows = saved.rows.clone();
            state.empty_message = saved.empty_message;
            state.highlight_term = saved.highlight_term;
            state.badge = saved.badge;
            state.everything_active = saved.everything_active;
            state.azure_live_shown = saved.azure_live_shown;
            state.azure_work_items_active = saved.azure_work_items_active;
            state.azure_pull_requests_live_active = saved.azure_pull_requests_live_active;
            state.azure_pipelines_live_active = saved.azure_pipelines_live_active;
            state.azure_live_combined = saved.azure_live_combined;
            Some((
                target,
                deferred_azure,
                state.list,
                labels,
                saved.rows,
                saved.selected_row,
                state.window,
                state.dpi,
            ))
        })?;
    if let Some(list) = list {
        populate_list(list, &labels, &rows);
        super::input::select_at(Some(list), selected_row);
    }
    super::search::invalidate_search_bar(window, dpi);
    Some((target, deferred))
}

/// 保存した行の並びから、リストボックスのラベルを作り直す。
fn labels_for(saved: &Saved) -> Vec<HSTRING> {
    saved
        .rows
        .iter()
        .map(|row| match row {
            RowKind::Item(index) => saved
                .results
                .get(*index)
                .map_or_else(HSTRING::new, |entry| {
                    HSTRING::from(format!(
                        "{}    {}",
                        entry.name,
                        super::draw_row::entry_context(entry)
                    ))
                }),
            RowKind::Header(label) => HSTRING::from(*label),
            RowKind::Message => HSTRING::from(saved.empty_message.as_deref().unwrap_or_default()),
        })
        .collect()
}

/// `Enter`: 選んだ操作を、開く前の一覧へ戻してから実行する。
pub(super) fn run() {
    let Some(Action::MenuOperation(operation)) =
        super::input::selected_entry().map(|entry| entry.action)
    else {
        return;
    };
    let Some((target, deferred)) = close_inner() else {
        return;
    };
    // 実行系は一覧の選択行を対象にする。戻した選択が対象でなければ何もしない
    if super::input::selected_entry().as_ref() == Some(&target) {
        let editor = STATE.with(|state| state.borrow().index.editor_command.clone());
        if let Some(action) = replaced_action(operation, &editor) {
            super::input::queue_selected_as(action);
        } else {
            match operation {
                Operation::Run => super::input::queue_selected_as(target.action),
                Operation::Browse => super::path_browse::tab(false),
                Operation::RunElevated => super::input::queue_selected_elevated(),
                Operation::CloseWindow => super::input::close_selected_window(),
                Operation::CopyPath => super::input::copy_selected_path(),
                Operation::CopyBranch => super::input::copy_selected_branch(),
                Operation::Reveal => super::input::reveal_selected_in_explorer(),
                Operation::AddToFavorites => super::input::add_selected_to_favorites(),
                Operation::SetAlias => super::alias_edit::begin(),
                // `replaced_action` で処理済み
                Operation::NewWindow
                | Operation::ReuseWindow
                | Operation::OpenInTerminal
                | Operation::OpenInEditor => {}
            }
        }
    }
    // 選択検証・実行が済んだ後で、操作一覧中に届いていた応答を反映する
    replay_deferred_azure(deferred);
}

fn set_text(edit: HWND, text: &str) {
    unsafe {
        let _ = SetWindowTextW(edit, &HSTRING::from(text));
    }
    let end = text.encode_utf16().count();
    super::input::place_cursor(edit, end);
}
