//! 都度組み立てる候補 (`k ` / `cs ` / `vs ` / `al `) の絞り込み表示。

use std::cell::RefCell;

use super::search::{build_rows, populate_list};
use super::{MAX_LIST_RESULTS, State};
use crate::quick_launch::Snapshot;

/// `k ` の絞り込み表示。プロセス一覧は `k ` に入った最初の打鍵で取り、
/// 抜けるまで使い回す (`State::process_snapshot`)。借用を外してから絞り込む。
pub(super) fn show_process_results(state: &RefCell<State>, text: &str) {
    let cached = state.borrow_mut().process_snapshot.take();
    let processes =
        cached.unwrap_or_else(|| Snapshot::new(crate::quick_launch::kill_process_entries()));
    show_snapshot_results(state, &processes, text, false);
    state.borrow_mut().process_snapshot = Some(processes);
}

/// `cs ` の絞り込み表示。候補と検索キーは `agent_sessions::latest()` が
/// 同じ間だけ使い回し、スキャンが差し替わったら作り直す。
pub(super) fn show_session_results(state: &RefCell<State>, text: &str) {
    let latest = crate::agent_sessions::latest();
    let cached = state
        .borrow_mut()
        .session_snapshot
        .take()
        .filter(|(seen, _)| std::sync::Arc::ptr_eq(seen, &latest));
    let sessions = match cached {
        Some((_, sessions)) => sessions,
        None => Snapshot::new(crate::quick_launch::agent_session_entries(&latest)),
    };
    show_snapshot_results(state, &sessions, text, true);
    state.borrow_mut().session_snapshot = Some((latest, sessions));
}

/// `k ` (実行中プロセス、FR-9.15.2) / `cs ` (過去セッション、FR-9.15.6) の
/// スナップショットを、残りの文字列で絞り込む。Everything と違い外部 IPC を
/// 伴わないので、非同期にせずキー入力のたびに同期で完結する。
pub(super) fn show_snapshot_results(
    state: &RefCell<State>,
    snapshot: &Snapshot,
    text: &str,
    paths: bool,
) {
    let (list, labels, rows) = {
        let mut state = state.borrow_mut();
        state.everything_active = false;
        state.empty_message = None;
        state.previous_query = None;
        state.highlight_term = text.to_string();
        state.results = snapshot
            .search(text, paths, &state.index.ranking)
            .into_iter()
            .take(MAX_LIST_RESULTS)
            .cloned()
            .collect();
        let (labels, rows) = build_rows(&state.results, &[]);
        state.rows = rows.clone();
        (state.list, labels, rows)
    };
    let Some(list) = list else {
        return;
    };
    populate_list(list, &labels, &rows);
}

/// `al ` の一覧 (FR-9.30.1)。閉じたウィンドウ・タブはここで外す。
pub(super) fn show_alias_results(state: &RefCell<State>, text: &str) {
    let (list, labels, rows) = {
        let mut state = state.borrow_mut();
        state.index.prune_live_aliases();
        state.everything_active = false;
        state.previous_query = Some(format!("{}{text}", crate::quick_launch::ALIAS_LIST_PREFIX));
        state.highlight_term = text.to_string();
        state.results = state
            .index
            .alias_rows(text)
            .into_iter()
            .take(MAX_LIST_RESULTS)
            .map(|row| row.display)
            .collect();
        state.empty_message = state
            .results
            .is_empty()
            .then(|| "No aliases. Select a candidate and press F2 to add one.".to_string());
        let (labels, rows) = build_rows(&state.results, &[]);
        let (labels, rows) =
            super::list::with_message(labels, rows, state.empty_message.as_deref());
        state.rows = rows.clone();
        (state.list, labels, rows)
    };
    let Some(list) = list else {
        return;
    };
    populate_list(list, &labels, &rows);
}

/// 背景で差し替わったワークスペースだけ検索キーを作り直す。
pub(super) fn show_workspace_results(state: &RefCell<State>, text: &str) {
    let latest = if state.borrow().workspaces_enabled {
        crate::editor_workspaces::latest()
    } else {
        std::sync::Arc::default()
    };
    let cached = state
        .borrow_mut()
        .workspace_snapshot
        .take()
        .filter(|(seen, _)| std::sync::Arc::ptr_eq(seen, &latest));
    let snapshot = cached
        .map(|(_, snapshot)| snapshot)
        .unwrap_or_else(|| Snapshot::new(crate::editor_workspaces::entries(&latest)));
    show_snapshot_results(state, &snapshot, text, true);
    state.borrow_mut().workspace_snapshot = Some((latest, snapshot));
}
