//! `azure_live/mod.rs` のテスト。

use super::*;
use crate::quick_launch::{Action, PipelineFilter, PullRequestFilter, WorkItemFilter};
use windows::Win32::Foundation::HWND;

fn sample_entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        breadcrumb: String::new(),
        path: "https://example.com/".into(),
        action: Action::OpenUrl("https://example.com/".into()),
        branch: None,
        azure: None,
    }
}

#[test]
fn repeating_combined_live_search_keeps_existing_results_and_pending_replies() {
    let query = "report";
    let now = Instant::now();
    let mut kept = Vec::new();
    for completed in [false, true] {
        let existing = sample_entry("Existing result");
        let mut state = State {
            window: Some(HWND::default()),
            list: Some(HWND::default()),
            azure_live_combined: (!completed).then(|| CombinedLiveSearch::new(2)),
            azure_work_items_active: !completed,
            azure_pipelines_live_active: !completed,
            azure_live_shown: true,
            results: vec![existing.clone()],
            ..State::default()
        };
        state.azure_devops.enabled = true;
        let filters = [
            (
                LiveSearchKind::PullRequests,
                format!("pr:{:?}:{query}", PullRequestFilter::default().for_live()),
            ),
            (
                LiveSearchKind::WorkItems,
                format!("wit:{:?}:{query}", WorkItemFilter::default()),
            ),
            (
                LiveSearchKind::Pipelines,
                format!("pipeline:{:?}:{query}", PipelineFilter::All),
            ),
        ];
        for (kind, key) in filters {
            assert!(state.azure_live_search_gate.try_start(kind, &key, now));
            if completed {
                state.azure_live_search_gate.finish(kind, now);
            }
        }
        let state = RefCell::new(state);

        assert!(!start_azure_combined_live_search(&state, query));

        let state = state.borrow();
        let expected_message = if completed {
            SuppressReason::Cooldown.message()
        } else {
            SuppressReason::AlreadyRunning.message()
        };
        kept.push(
            state.results == [existing]
                && state.azure_live_shown
                && state.azure_live_combined.is_some() != completed
                && state.azure_work_items_active != completed
                && state.azure_pipelines_live_active != completed
                && state.empty_message.as_deref() == Some(expected_message),
        );
    }
    assert_eq!(kept, [true, true]);
}

#[test]
fn combined_live_search_fairly_allocates_slots_across_all_three_kinds() {
    let mut combined = CombinedLiveSearch::new(3);
    let prs: Vec<_> = (0..100).map(|i| sample_entry(&format!("pr-{i}"))).collect();
    let wis: Vec<_> = (0..5).map(|i| sample_entry(&format!("wi-{i}"))).collect();
    let pipes: Vec<_> = (0..5).map(|i| sample_entry(&format!("pipe-{i}"))).collect();

    let _ = combined.absorb(LiveSearchKind::PullRequests, prs, None);
    let _ = combined.absorb(LiveSearchKind::WorkItems, wis, None);
    let (merged, message) = combined.absorb(LiveSearchKind::Pipelines, pipes, None);

    assert_eq!(merged.len(), MAX_LIST_RESULTS);
    assert_eq!(
        merged.iter().filter(|e| e.name.starts_with("pr-")).count(),
        14
    );
    assert_eq!(
        merged.iter().filter(|e| e.name.starts_with("wi-")).count(),
        5
    );
    assert_eq!(
        merged
            .iter()
            .filter(|e| e.name.starts_with("pipe-"))
            .count(),
        5
    );
    let message = message.expect("truncation message");
    assert_eq!(
        message,
        "+86 more — refine the query or use az pr / az wit / az pipeline"
    );
}

#[test]
fn combined_live_search_uses_all_slots_for_a_single_kind() {
    let mut combined = CombinedLiveSearch::new(3);
    let wis: Vec<_> = (0..40).map(|i| sample_entry(&format!("wi-{i}"))).collect();

    let _ = combined.absorb(LiveSearchKind::PullRequests, Vec::new(), None);
    let (merged, message) = combined.absorb(LiveSearchKind::WorkItems, wis, None);

    assert_eq!(merged.len(), MAX_LIST_RESULTS);
    assert!(merged.iter().all(|e| e.name.starts_with("wi-")));
    assert_eq!(
        message.as_deref(),
        Some("+16 more — refine the query or use az pr / az wit / az pipeline")
    );
}

#[test]
fn combined_live_search_appends_truncation_note_after_existing_messages() {
    let mut combined = CombinedLiveSearch::new(2);
    let prs: Vec<_> = (0..30).map(|i| sample_entry(&format!("pr-{i}"))).collect();
    let (_, message) = combined.absorb(
        LiveSearchKind::PullRequests,
        prs,
        Some("Partial results (org/p: HTTP 401 auth failed)".into()),
    );
    assert_eq!(
        message.as_deref(),
        Some(
            "Partial results (org/p: HTTP 401 auth failed) / +6 more — refine the query or use az pr / az wit / az pipeline"
        )
    );
}

#[test]
fn live_search_gate_reports_specific_suppression_reasons() {
    let now = Instant::now();
    let mut gate = LiveSearchGate::default();
    assert_eq!(
        gate.try_start_with_reason(LiveSearchKind::WorkItems, "wit:a", now),
        StartDecision::Allow
    );
    assert_eq!(
        gate.try_start_with_reason(LiveSearchKind::WorkItems, "wit:b", now),
        StartDecision::AlreadyRunning
    );
    gate.finish(LiveSearchKind::WorkItems, now);
    assert_eq!(
        gate.try_start_with_reason(
            LiveSearchKind::WorkItems,
            "WIT:A",
            now + Duration::from_secs(1)
        ),
        StartDecision::Cooldown
    );
    assert_eq!(
        gate.try_start_with_reason(
            LiveSearchKind::WorkItems,
            "wit:b",
            now + Duration::from_secs(1)
        ),
        StartDecision::Allow
    );
}
