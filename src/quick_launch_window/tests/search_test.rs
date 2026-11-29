use super::super::azure_live::{
    accepts_azure_work_item_reply, invalidate_azure_live_searches, live_pull_request_search_entry,
    missing_azure_item_id, missing_azure_pull_request_id, start_azure_work_item_query,
};
use super::super::search::{
    accepts_everything_reply, build_rows, next_everything_reply_id, refinable_search_term,
};
use super::super::{RowKind, STATE, State};
use crate::config::OpenMode;
use crate::quick_launch::{Action, Entry, Snapshot};
use std::time::{Duration, Instant};

fn folder_entry(name: &str) -> Entry {
    Entry {
        azure: None,
        name: name.to_string(),
        breadcrumb: String::new(),
        path: format!(r"C:\{name}"),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    }
}

#[test]
fn stale_everything_reply_is_rejected_after_a_new_query() {
    let first = next_everything_reply_id(0);
    let second = next_everything_reply_id(first);

    assert!(!accepts_everything_reply(true, second, first));
    assert!(accepts_everything_reply(true, second, second));
    assert!(!accepts_everything_reply(false, second, second));
}

#[test]
fn snapshot_search_rejects_pending_everything_replies() {
    let state = std::cell::RefCell::new(State::default());
    state.borrow_mut().everything_active = true;
    state.borrow_mut().everything_reply_id = 123;
    super::super::snapshot::show_snapshot_results(
        &state,
        &Snapshot::new(vec![folder_entry("session")]),
        "",
        true,
    );
    let state = state.borrow();
    assert!(!accepts_everything_reply(
        state.everything_active,
        state.everything_reply_id,
        123
    ));
    assert_eq!(state.results[0].name, "session");
}

#[test]
fn stale_azure_work_item_request_is_rejected_after_more_typing() {
    assert!(!accepts_azure_work_item_reply(true, 8, 7));
    assert!(!accepts_azure_work_item_reply(false, 8, 8));
    assert!(accepts_azure_work_item_reply(true, 8, 8));
}

#[test]
fn editing_a_query_invalidates_all_pending_live_replies() {
    STATE.with(|state| {
        *state.borrow_mut() = State::default();
        {
            let mut state = state.borrow_mut();
            state.azure_work_items_active = true;
            state.azure_work_item_reply_id = 7;
            state.azure_pull_requests_live_active = true;
            state.azure_pipelines_live_active = true;
        }

        invalidate_azure_live_searches(&mut state.borrow_mut());
        start_azure_work_item_query(state, "az wit new query", Default::default(), "new query");

        let state = state.borrow();
        assert!(!accepts_azure_work_item_reply(
            state.azure_work_items_active,
            state.azure_work_item_reply_id,
            7,
        ));
        assert!(!state.azure_pull_requests_live_active);
        assert!(!state.azure_pipelines_live_active);
    });
}

/// `az <query>` の集約 Live 検索が応答を待つ間に入力が変わると、その集約は
/// もう表示されない。残したままにすると、次に単独種別の Live 検索
/// (`az wit foo` 等) を投げたとき前の検索の PR / Pipeline が結果に混ざる。
#[test]
fn editing_a_query_also_drops_the_combined_live_search_buffer() {
    STATE.with(|state| {
        *state.borrow_mut() = State::default();
        state.borrow_mut().azure_live_combined =
            Some(super::super::azure_live::CombinedLiveSearch::new(3));

        invalidate_azure_live_searches(&mut state.borrow_mut());

        assert!(state.borrow().azure_live_combined.is_none());
    });
}

/// `az wit ` のキャッシュ検索へ戻った時点でも同じ理由で捨てる。
#[test]
fn returning_to_the_cached_work_item_query_drops_the_combined_buffer() {
    STATE.with(|state| {
        *state.borrow_mut() = State::default();
        state.borrow_mut().azure_live_combined =
            Some(super::super::azure_live::CombinedLiveSearch::new(3));

        start_azure_work_item_query(state, "az wit anything", Default::default(), "anything");

        assert!(state.borrow().azure_live_combined.is_none());
    });
}

#[test]
fn refined_search_only_reuses_candidates_for_a_narrower_local_query() {
    assert_eq!(refinable_search_term(Some("way"), "wayp", 1), Some("wayp"));
    assert_eq!(
        refinable_search_term(Some("b git"), "b gith", 1),
        Some("gith")
    );
    assert_eq!(refinable_search_term(Some("b git"), "h git", 1), None);
    assert_eq!(refinable_search_term(Some("way"), "way", 1), None);
    assert_eq!(refinable_search_term(Some(""), "way", 1), None);
    assert_eq!(refinable_search_term(None, "way", 1), None);
    assert_eq!(refinable_search_term(Some("f read"), "f readm", 1), None);
    assert_eq!(refinable_search_term(Some("az pr"), "az pra", 1), None);
    // 通常検索中に `ps ` を打ち足してターミナル検索モードへ入った直後は、
    // 通常検索の結果 (フォルダ以外を含む) を絞り込むのではなく、
    // Index::search の `ps ` 専用索引を新たに引き直す必要がある。
    // `local_search_scope` が "ps " を認識せず両方 "normal" 扱いになると、
    // ここが誤って Some を返し、フォルダ限定の絞り込みが効かなくなる
    // (実機で `ps` から `ps waypoint` と打った際に再現)。
    assert_eq!(refinable_search_term(Some("ps"), "ps waypoint", 1), None);
    assert_eq!(
        refinable_search_term(Some("ps way"), "ps wayp", 1),
        Some("wayp")
    );
    // `ps ` と同じ理由で `cx ` も欠けていた: 通常検索中に `cx ` を打ち足して
    // Codex 起動モードへ入った直後、フォルダ以外を含む通常検索の結果を
    // 誤って絞り込んでしまい、Index::search の `cx ` 専用索引 (フォルダのみ)
    // が引き直されなかった (実機で `codex` から `cx ` と打った際に再現)。
    assert_eq!(refinable_search_term(Some("codex"), "cx waypoint", 1), None);
    assert_eq!(
        refinable_search_term(Some("cx way"), "cx wayp", 1),
        Some("wayp")
    );
}

/// 前回の結果が表示上限 (`MAX_LIST_RESULTS`) ちょうどで切り詰められていた
/// 場合、絞り込みの母集団を前回の結果だけに限定すると、切り詰めで落ちた
/// 候補 (今回の絞り込みでは本来ヒットするはずのもの) を拾えなくなる。
/// この回だけは最適化を使わず、全候補への再検索に倒すべき。
#[test]
fn refined_search_is_skipped_when_previous_results_were_truncated() {
    assert_eq!(
        refinable_search_term(Some("way"), "wayp", super::super::MAX_LIST_RESULTS),
        None
    );
    // 上限未満なら、切り詰めが起きていないので最適化を使ってよい
    assert_eq!(
        refinable_search_term(Some("way"), "wayp", super::super::MAX_LIST_RESULTS - 1),
        Some("wayp")
    );
}

#[test]
fn refining_romaji_rechecks_candidates_when_syllables_change() {
    let entries = [folder_entry("なまえ")];
    let ranking = crate::quick_launch_history::Ranking::default();
    let search_order = crate::quick_launch::SearchOrder::OpenTargetsFirst;
    assert!(
        crate::quick_launch::search_entries(&entries, "n", false, &ranking, search_order)
            .is_empty()
    );
    assert_eq!(
        crate::quick_launch::search_entries(&entries, "na", false, &ranking, search_order).len(),
        1
    );
    assert_eq!(refinable_search_term(Some("n"), "na", 0), None);
}

/// リストへ流し込む上限は、ウィンドウに実際に映る行数 (`visible_results`
/// の上限 24) 以上あれば足り、それを超えて作った行は画面に出ないまま
/// 1 打鍵ごとの `LB_ADDSTRING` と `WM_MEASUREITEM` を増やすだけになる
/// (`az wit` のキャッシュ 300 件規模でカクつきとして表面化した)。
/// 両者がずれると無駄が再発するので、ここで結び付けておく。
#[test]
fn list_result_cap_matches_the_largest_visible_row_count() {
    assert_eq!(super::super::MAX_LIST_RESULTS, 24);
    // Everything も同じ枠で先に絞っている (要求段階での上限)
    assert_eq!(
        super::super::EVERYTHING_MAX_RESULTS as usize,
        super::super::MAX_LIST_RESULTS
    );
}

#[test]
fn build_rows_without_headers_is_a_flat_one_to_one_mapping() {
    let results = vec![folder_entry("a"), folder_entry("b")];
    let (labels, rows) = build_rows(&results, &[]);
    assert_eq!(labels.len(), 2);
    assert!(matches!(
        rows.as_slice(),
        [RowKind::Item(0), RowKind::Item(1)]
    ));
}

#[test]
fn build_rows_inserts_a_header_row_before_each_section_start() {
    let results = vec![folder_entry("a"), folder_entry("b"), folder_entry("c")];
    // "Folders" は results[0] の直前、"Apps" は results[2] の直前に挿入される想定
    let section_headers = [(0, "Folders"), (2, "Apps")];
    let (labels, rows) = build_rows(&results, &section_headers);
    assert_eq!(labels.len(), 5);
    assert!(matches!(
        rows.as_slice(),
        [
            RowKind::Header("Folders"),
            RowKind::Item(0),
            RowKind::Item(1),
            RowKind::Header("Apps"),
            RowKind::Item(2),
        ]
    ));
}

#[test]
fn live_search_gate_blocks_overlap_and_recent_duplicate_but_allows_other_query() {
    use super::super::azure_live::LiveSearchKind::WorkItems;
    let now = Instant::now();
    let mut gate = super::super::azure_live::LiveSearchGate::default();

    assert!(gate.try_start(WorkItems, "wit:one", now));
    assert!(!gate.try_start(WorkItems, "wit:two", now));
    gate.finish(WorkItems, now + Duration::from_secs(10));
    assert!(!gate.try_start(WorkItems, "WIT:ONE", now + Duration::from_secs(11)));
    assert!(gate.try_start(WorkItems, "wit:two", now + Duration::from_secs(11)));
    gate.finish(WorkItems, now + Duration::from_secs(11));
    assert!(gate.try_start(WorkItems, "wit:one", now + Duration::from_secs(12)));
}

/// `az <query>` は 3 種を同時に投げるので、gate は種別ごとに独立している
/// 必要がある。1 本の gate を共有していたとき、2 本目以降が自分自身に
/// 弾かれて Live 検索が 1 種しか走らなかった。
#[test]
fn live_search_gate_allows_all_kinds_at_once() {
    use super::super::azure_live::LiveSearchKind::{Pipelines, PullRequests, WorkItems};
    let now = Instant::now();
    let mut gate = super::super::azure_live::LiveSearchGate::default();

    assert!(gate.try_start(PullRequests, "pr:x", now));
    assert!(gate.try_start(WorkItems, "wit:x", now));
    assert!(gate.try_start(Pipelines, "pipeline:x", now));
}

/// 集約 Live 検索 (`az <query>`) は、全種そろう前でも届いた分を表示し、
/// 最後の応答で確定する。PR → Work Item → Pipeline の順に並べる。
#[test]
fn combined_live_search_merges_results_as_they_arrive() {
    use super::super::azure_live::{CombinedLiveSearch, LiveSearchKind};
    use crate::quick_launch::{Action, Entry};

    fn entry(name: &str) -> Entry {
        Entry {
            azure: None,
            name: name.to_string(),
            breadcrumb: String::new(),
            path: String::new(),
            action: Action::OpenUrl(String::new()),
            branch: None,
        }
    }

    let mut combined = CombinedLiveSearch::new(3);

    // 1 種目は 0 件でも、残りを待っている間は「検索中」のまま
    let (merged, message) = combined.absorb(LiveSearchKind::WorkItems, Vec::new(), None);
    assert!(merged.is_empty());
    assert_eq!(message.as_deref(), Some("Searching Azure DevOps…"));

    // 2 種目が返れば、残りを待たずにその分を表示する
    let (merged, message) =
        combined.absorb(LiveSearchKind::PullRequests, vec![entry("pr-1")], None);
    assert_eq!(
        merged
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["pr-1"]
    );
    assert_eq!(message, None);

    // PR → Work Item → Pipeline の順で並ぶ
    let (merged, message) = combined.absorb(LiveSearchKind::Pipelines, vec![entry("pipe-1")], None);
    assert_eq!(
        merged
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["pr-1", "pipe-1"]
    );
    assert_eq!(message, None);
}

/// 全種が 0 件だったときだけ「見つからない」を出す。
#[test]
fn combined_live_search_reports_empty_only_when_all_kinds_finish() {
    use super::super::azure_live::{CombinedLiveSearch, LiveSearchKind};

    let mut combined = CombinedLiveSearch::new(2);
    let (_, message) = combined.absorb(LiveSearchKind::PullRequests, Vec::new(), None);
    assert_eq!(message.as_deref(), Some("Searching Azure DevOps…"));
    let (merged, message) = combined.absorb(LiveSearchKind::WorkItems, Vec::new(), None);
    assert!(merged.is_empty());
    assert_eq!(message.as_deref(), Some("No Azure DevOps results."));
}

#[test]
fn combined_live_search_keeps_failure_notice_when_another_kind_has_matches() {
    use super::super::azure_live::{CombinedLiveSearch, LiveSearchKind};
    let mut combined = CombinedLiveSearch::new(2);
    combined.absorb(
        LiveSearchKind::WorkItems,
        Vec::new(),
        Some("Search unavailable (org/failed)".into()),
    );
    let entry = Entry {
        azure: None,
        name: "PR 1: Fix".into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::OpenUrl(String::new()),
        branch: None,
    };
    let (results, message) = combined.absorb(
        LiveSearchKind::PullRequests,
        vec![entry],
        Some("Live PR: active".into()),
    );
    assert_eq!(results.len(), 1);
    assert!(
        message
            .unwrap()
            .starts_with("Search unavailable (org/failed)")
    );
}

/// PR 番号を指定したのに、その ID の候補がキャッシュに無い状態。番号が
/// 部分一致する別 PR が 1 件でも居ると `results.is_empty()` が false になり、
/// 以前はライブ検索の入口が出ずに正解へ辿り着けなかった。
#[test]
fn azure_item_id_query_without_an_exact_hit_is_reported_missing() {
    let pull_request = |name: &str| Entry {
        azure: None,
        name: name.into(),
        breadcrumb: "Azure DevOps — org/Waypoint — active".into(),
        path: "https://dev.azure.com/org/Waypoint/_git/app/pullrequest/1".into(),
        action: Action::OpenUrl("https://dev.azure.com/org/Waypoint/_git/app/pullrequest/1".into()),
        branch: None,
    };

    let near_misses = [
        pull_request("PR 123456: Unrelated rollout"),
        pull_request("PR 999: Fix 12345 crash"),
    ];
    assert!(missing_azure_item_id(&near_misses, "12345"));

    let with_exact = [
        pull_request("PR 123456: Unrelated rollout"),
        pull_request("PR 12345: Add launcher shortcut"),
    ];
    assert!(!missing_azure_item_id(&with_exact, "12345"));
    // `#<番号>` も同じ ID 指定として扱う。
    assert!(missing_azure_item_id(&near_misses, "#12345"));
    assert!(!missing_azure_item_id(&with_exact, "#12345"));

    // Work Item は `12345: <title>` 形式。
    assert!(!missing_azure_item_id(
        &[pull_request("12345: Cache WIT results")],
        "12345"
    ));

    // 数字以外の検索語は ID 指定ではないので、この経路では足さない。
    assert!(!missing_azure_item_id(&near_misses, "rollout"));
    assert!(!missing_azure_item_id(&near_misses, ""));
}

/// `az <番号>` は Work Item と PR が同じ一覧に並ぶ。同じ番号の Work Item が
/// 居ても、PR が無ければ PR を直接引く入口を出す。
#[test]
fn cross_search_by_number_only_counts_pull_requests_as_a_hit() {
    let entry = |name: &str| Entry {
        azure: None,
        name: name.into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::OpenUrl(String::new()),
        branch: None,
    };
    assert!(missing_azure_pull_request_id(
        &[entry("68: Cache WIT results")],
        "68"
    ));
    assert!(!missing_azure_pull_request_id(
        &[entry("PR 68: Add launcher shortcut")],
        "68"
    ));
    assert!(!missing_azure_pull_request_id(&[], "rollout"));
}

/// 番号指定の入口は一覧の検索ではなく番号での取得だと分かる文言にする。
#[test]
fn live_pull_request_entry_for_a_number_says_it_fetches_by_number() {
    let entry = live_pull_request_search_entry(Default::default(), "68");
    assert_eq!(entry.name, "Look up PR 68 on Azure DevOps");
    assert!(
        entry.breadcrumb.contains("by number"),
        "{}",
        entry.breadcrumb
    );

    let entry = live_pull_request_search_entry(Default::default(), "rollout");
    assert!(
        entry.name.contains("matching \"rollout\""),
        "{}",
        entry.name
    );
}

fn browser_tab(id: i32, title: &str) -> crate::browser_tabs::Tab {
    crate::browser_tabs::Tab {
        id,
        window_id: 1,
        title: title.to_string(),
        url: format!("https://example.com/{id}"),
        source: None,
    }
}

/// 拡張は内容が変わらない通知でも全タブを送る。同じ一覧なら索引を作り直さない。
#[test]
fn replacing_browser_tabs_with_the_same_list_does_not_rebuild_the_index() {
    use crate::browser_tabs::Browser;
    STATE.with(|state| *state.borrow_mut() = State::default());
    let tabs = || vec![browser_tab(1, "one"), browser_tab(2, "two")];

    super::super::replace_browser_tabs(Browser::Chrome, None, tabs());
    assert_eq!(STATE.with(|s| s.borrow().index.tabs.len()), 2);

    // 再構築されたかは、索引側のタブを空にして見分ける
    STATE.with(|s| s.borrow_mut().index.tabs.clear());
    super::super::replace_browser_tabs(Browser::Chrome, None, tabs());
    assert!(STATE.with(|s| s.borrow().index.tabs.is_empty()));

    super::super::replace_browser_tabs(
        Browser::Chrome,
        None,
        vec![browser_tab(1, "one"), browser_tab(2, "renamed")],
    );
    assert_eq!(STATE.with(|s| s.borrow().index.tabs.len()), 2);

    // 別ブラウザの一覧は互いに影響しない
    super::super::replace_browser_tabs(Browser::Edge, None, vec![browser_tab(9, "edge")]);
    assert_eq!(STATE.with(|s| s.borrow().index.tabs.len()), 3);
}

/// 打鍵ごとに走る行ラベル組み立て (24 行)。
#[test]
#[ignore = "手動計測用"]
fn bench_build_rows() {
    let results: Vec<Entry> = (0..24)
        .map(|i| Entry {
            azure: None,
            name: format!("project-{i}"),
            breadcrumb: "Folders — work".to_string(),
            path: format!(r"E:\projects\group{}\project-{i}\src", i % 8),
            action: Action::OpenFolder(OpenMode::NewWindow),
            branch: Some("main".to_string()),
        })
        .collect();
    let start = Instant::now();
    for _ in 0..5000 {
        std::hint::black_box(build_rows(&results, &[]));
    }
    println!(
        "build_rows x24 {:>8.4} ms",
        start.elapsed().as_secs_f64() * 1000.0 / 5000.0
    );
}

#[test]
fn disabled_workspaces_hide_even_a_cached_snapshot() {
    let state = std::cell::RefCell::new(State::default());
    state.borrow_mut().workspace_snapshot = Some((
        std::sync::Arc::default(),
        Snapshot::new(vec![folder_entry("cached workspace")]),
    ));
    super::super::snapshot::show_workspace_results(&state, "");
    assert!(state.borrow().results.is_empty());
}
