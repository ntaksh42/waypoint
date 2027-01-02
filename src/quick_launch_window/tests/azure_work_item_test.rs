use super::super::azure_live::{
    filtered_live_message, missing_azure_work_item_id, work_item_lookup_entry,
};
use crate::azure_devops::Kind;
use crate::quick_launch::{Action, AzureMeta, Entry, WorkItemFilter};

fn entry(name: &str, kind: Option<Kind>) -> Entry {
    Entry {
        azure: kind.map(|kind| AzureMeta {
            kind,
            work_item_type: None,
            work_item_style: None,
            status: String::new(),
            is_mine: false,
            needs_my_review: false,
            is_draft: false,
            ready_to_complete: false,
        }),
        name: name.into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::OpenUrl(String::new()),
        branch: None,
    }
}

/// `az <番号>` で同じ番号の PR が居ても、Work Item が無ければ Work Item の入口を出す。
#[test]
fn cross_search_by_number_only_counts_work_items_as_a_work_item_hit() {
    assert!(missing_azure_work_item_id(
        &[entry("PR 68: Add launcher", Some(Kind::PullRequest))],
        "68"
    ));
    assert!(!missing_azure_work_item_id(
        &[entry("68: Cache WIT results", Some(Kind::WorkItem))],
        "68"
    ));
    assert!(!missing_azure_work_item_id(&[], "rollout"));
}

/// 入口は `#<番号>` で Live 検索へ渡し、ID 完全一致の取得にする。
#[test]
fn work_item_lookup_entry_fetches_by_exact_id() {
    let lookup = work_item_lookup_entry(" 68 ");
    assert_eq!(lookup.name, "Look up Work Item 68 on Azure DevOps");
    assert_eq!(
        lookup.action,
        Action::AzureLiveWorkItemSearch {
            filter: WorkItemFilter::default(),
            query: "#68".to_string(),
        }
    );
}

#[test]
fn live_message_explains_when_attributes_drop_every_fetched_item() {
    let range = Some("Live work items: up to 300 per project.".to_string());
    assert_eq!(filtered_live_message(5, 2, range.clone()), range);
    assert_eq!(filtered_live_message(0, 0, range.clone()), range);
    let message = filtered_live_message(5, 0, range).unwrap();
    assert!(message.starts_with("None of the 5 fetched work items match the attributes."));
    assert!(message.contains("up to 300"));
}

#[test]
fn start_azure_live_search_early_returns_leave_active_false_and_results_intact() {
    use super::super::State;
    use super::super::azure_live::{
        start_azure_pipeline_live_search, start_azure_pull_request_live_search,
        start_azure_work_item_live_search,
    };
    use crate::quick_launch::{PipelineFilter, PullRequestFilter};
    use std::cell::RefCell;
    use windows::Win32::Foundation::HWND;

    let seed = entry("Existing", Some(Kind::WorkItem));
    let state = RefCell::new(State {
        list: Some(HWND::default()),
        window: None,
        results: vec![seed.clone()],
        ..State::default()
    });
    assert!(!start_azure_work_item_live_search(
        &state,
        WorkItemFilter::default(),
        "bug"
    ));
    assert!(!start_azure_pull_request_live_search(
        &state,
        PullRequestFilter::default(),
        "pr"
    ));
    assert!(!start_azure_pipeline_live_search(
        &state,
        PipelineFilter::All,
        "ci"
    ));
    let s = state.borrow();
    assert!(!s.azure_work_items_active);
    assert!(!s.azure_pull_requests_live_active);
    assert!(!s.azure_pipelines_live_active);
    assert_eq!(s.results, [seed]);

    // list が None でも active が立たず、results が保たれる
    let state = RefCell::new(State {
        list: None,
        window: Some(HWND::default()),
        results: vec![entry("Keep", None)],
        ..State::default()
    });
    assert!(!start_azure_work_item_live_search(
        &state,
        WorkItemFilter::default(),
        "bug"
    ));
    assert!(!start_azure_pull_request_live_search(
        &state,
        PullRequestFilter::default(),
        "pr"
    ));
    assert!(!start_azure_pipeline_live_search(
        &state,
        PipelineFilter::All,
        "ci"
    ));
    let s = state.borrow();
    assert!(!s.azure_work_items_active);
    assert!(!s.azure_pull_requests_live_active);
    assert!(!s.azure_pipelines_live_active);
    assert_eq!(s.results.len(), 1);
}
