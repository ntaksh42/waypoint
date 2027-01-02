//! `az pr` — Pull Request のライブ検索。

use std::cell::RefCell;
use std::time::Instant;

use super::super::search::{next_azure_reply_id, populate_empty_message, populate_list};
use super::super::{MAX_LIST_RESULTS, RowKind, STATE, State, WM_QUICK_LAUNCH_AZURE_RESULTS};
use super::{
    AzureLiveSearchStart, LiveSearchKind, apply_live_results, invalidate_azure_live_searches,
    show_disabled_message, show_suppression_message, suppress_reason,
};
use crate::quick_launch::Entry;

/// PR 検索がキャッシュで 0 件だったときにリストへ足す、ライブ検索への入口。
pub(in crate::quick_launch_window) fn live_pull_request_search_entry(
    filter: crate::quick_launch::PullRequestFilter,
    query: &str,
) -> Entry {
    let term = crate::quick_launch::split_repository_query(query).1;
    // 番号指定は一覧の検索ではなく PR 単体の API を直接叩く
    // (`search_pull_requests_live_async`)。何が起きるかを文言で区別する
    // 状態を省くと Live は active だけを引く (`for_live`)。キャッシュ側の既定 (all) と
    // 違うので文言に出す
    let live_breadcrumb = if filter.status_explicit {
        "Not in cache — press Enter to search live (widens to 1 year)"
    } else {
        "Not in cache — press Enter to search active PRs live (widens to 1 year; add all for closed)"
    };
    let (label, breadcrumb) = if crate::azure_devops::is_item_id_query(term) {
        (
            format!("Look up PR {} on Azure DevOps", term.trim()),
            "Not in cache — press Enter to fetch it by number",
        )
    } else if term.is_empty() {
        (
            "Search Azure DevOps for older pull requests".to_string(),
            live_breadcrumb,
        )
    } else {
        (
            format!("Search Azure DevOps for pull requests matching \"{term}\""),
            live_breadcrumb,
        )
    };
    Entry {
        azure: None,
        name: label,
        breadcrumb: breadcrumb.to_string(),
        path: String::new(),
        action: crate::quick_launch::Action::AzureLivePullRequestSearch {
            filter,
            query: query.to_string(),
        },
        branch: None,
    }
}

/// 項目 ID 指定 (数字だけの検索語) なのに、先頭 ID が完全一致する候補が
/// 一覧に無いか。番号指定がキャッシュで取りこぼされたかの判定。
pub(in crate::quick_launch_window) fn missing_azure_item_id(
    results: &[Entry],
    query: &str,
) -> bool {
    let query = crate::quick_launch::split_repository_query(query).1;
    crate::azure_devops::is_item_id_query(query)
        && !results
            .iter()
            .any(|entry| crate::azure_devops::matches_item_id(&entry.name, query))
}

/// `az <番号>` 用。横断検索には Work Item (`12345: <title>`) も並ぶので、
/// 同じ番号の Work Item が居ても PR (`PR 12345: <title>`) が無ければ取りこぼし。
pub(in crate::quick_launch_window) fn missing_azure_pull_request_id(
    results: &[Entry],
    query: &str,
) -> bool {
    crate::azure_devops::is_item_id_query(query)
        && !results.iter().any(|entry| {
            entry.name.starts_with("PR ")
                && crate::azure_devops::matches_item_id(&entry.name, query)
        })
}

/// `AzureLivePullRequestSearch` が選ばれた。ウィンドウは閉じずにその場で
/// API 検索を投げ、結果が届いたらリストだけ差し替える。
pub(in crate::quick_launch_window) fn start_azure_pull_request_live_search(
    state: &RefCell<State>,
    filter: crate::quick_launch::PullRequestFilter,
    query: &str,
) -> bool {
    matches!(
        try_start_azure_pull_request_live_search(state, filter, query),
        AzureLiveSearchStart::Started
    )
}

pub(super) fn try_start_azure_pull_request_live_search(
    state: &RefCell<State>,
    filter: crate::quick_launch::PullRequestFilter,
    query: &str,
) -> AzureLiveSearchStart {
    let (list, window, settings) = {
        let state = state.borrow();
        (state.list, state.window, state.azure_devops.clone())
    };
    let (Some(list), Some(window)) = (list, window) else {
        return AzureLiveSearchStart::Suppressed(None);
    };
    if !settings.enabled {
        show_disabled_message(state, list);
        return AzureLiveSearchStart::Suppressed(None);
    }
    let filter = filter.for_live();
    // gate のキーには絞り込み条件を全部入れる。status と mine だけだと
    // `az pr active author x` → `az pr active reviewer x` のような切り替えが
    // 同じキーとみなされ、クールダウン中の 2 本目が黙って握り潰される。
    let key = format!("pr:{filter:?}:{}", query.trim());
    let decision = state
        .borrow_mut()
        .azure_live_search_gate
        .try_start_with_reason(LiveSearchKind::PullRequests, &key, Instant::now());
    if let Some(reason) = suppress_reason(decision) {
        if state.borrow().azure_live_combined.is_none() {
            show_suppression_message(state, reason);
        }
        return AzureLiveSearchStart::Suppressed(Some(reason));
    }
    let (reply_id, progress) = {
        let mut state = state.borrow_mut();
        // 集約モード (`az <query>`) では 3 種を同時に投げるので、他種別の
        // 実行中フラグや到着済みの結果を潰してはいけない
        if state.azure_live_combined.is_none() {
            invalidate_azure_live_searches(&mut state);
            state.results.clear();
        }
        state.azure_pull_requests_live_active = true;
        state.azure_pull_request_reply_id = next_azure_reply_id(state.azure_pull_request_reply_id);
        // 集約モードは Work Item / Pipeline と一覧を共有するのでハイライトを付けない
        state.highlight_term = if state.azure_live_combined.is_none() {
            crate::quick_launch::azure_highlight_term(
                crate::quick_launch::split_repository_query(query).1.trim(),
            )
            .to_string()
        } else {
            String::new()
        };
        // 集約モードでは 3 種の進捗を 1 行にまとめる (種別ごとの文言で
        // 上書きし合うと、どの検索が走っているか読めなくなる)
        let message = if state.azure_live_combined.is_some() {
            "Searching Azure DevOps…".to_string()
        } else {
            "Searching Azure DevOps pull requests…".to_string()
        };
        state.empty_message = Some(message.clone());
        state.rows = vec![RowKind::Message];
        (state.azure_pull_request_reply_id, message)
    };
    populate_empty_message(list, Some(&progress));
    crate::azure_devops::search_pull_requests_live_async(
        settings,
        filter.status.live_search_statuses(),
        filter,
        query.to_string(),
        reply_id,
        window,
        WM_QUICK_LAUNCH_AZURE_RESULTS,
    );
    AzureLiveSearchStart::Started
}

pub(in crate::quick_launch_window) fn accepts_azure_pull_request_reply(
    active: bool,
    expected: u32,
    received: u32,
) -> bool {
    active && expected == received
}

pub(in crate::quick_launch_window) fn handle_azure_pull_request_results(reply_id: u32) {
    if super::super::action_menu::defer_azure_reply(LiveSearchKind::PullRequests, reply_id) {
        return;
    }
    let Some(reply) = crate::azure_devops::take_pull_request_results(reply_id) else {
        return;
    };
    let outcome = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state
            .azure_live_search_gate
            .finish(LiveSearchKind::PullRequests, Instant::now());
        if !accepts_azure_pull_request_reply(
            state.azure_pull_requests_live_active,
            state.azure_pull_request_reply_id,
            reply_id,
        ) {
            return None;
        }
        state.azure_pull_requests_live_active = false;
        let fetched_entries: Vec<Entry> = reply
            .candidates
            .into_iter()
            .take(MAX_LIST_RESULTS)
            .map(pull_request_entry_from_candidate)
            .collect();
        let (labels, rows, empty_message) = apply_live_results(
            &mut state,
            LiveSearchKind::PullRequests,
            fetched_entries,
            reply.message,
        );
        Some((state.list, labels, rows, empty_message))
    });
    let Some((list, labels, rows, empty_message)) = outcome else {
        return;
    };
    if let Some(list) = list {
        if !rows.is_empty() {
            populate_list(list, &labels, &rows);
        } else {
            populate_empty_message(list, empty_message.as_deref());
        }
    }
}

fn pull_request_entry_from_candidate(candidate: crate::azure_devops::Candidate) -> Entry {
    Entry {
        azure: Some(crate::quick_launch::AzureMeta::from_candidate(&candidate)),
        name: candidate.name,
        breadcrumb: candidate.detail,
        path: candidate.url.clone(),
        action: crate::quick_launch::Action::OpenUrl(candidate.url),
        branch: candidate.branch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::azure_devops::{Candidate, Kind};

    #[test]
    fn live_pull_request_entry_preserves_source_branch() {
        let candidate = Candidate {
            kind: Kind::PullRequest,
            status: "active".into(),
            name: "PR 12: Keep branch".into(),
            detail: "Azure DevOps — org/proj — active — feat/demo → main".into(),
            branch: Some("feat/demo".into()),
            url: "https://dev.azure.com/org/proj/_git/app/pullrequest/12".into(),
            organization: "org".into(),
            project: "proj".into(),
            aliases: Vec::new(),
            priority: 0,
            is_mine: false,
            is_author: false,
            is_reviewer: false,
            needs_my_review: false,
            waiting_for_others: false,
            is_draft: false,
            ready_to_complete: false,
            is_stale: false,
            work_item_type: None,
        };
        let entry = pull_request_entry_from_candidate(candidate);
        assert_eq!(entry.branch.as_deref(), Some("feat/demo"));
    }
}
