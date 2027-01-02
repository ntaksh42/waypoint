//! `api/pull_requests.rs` のテスト。

use super::*;
use crate::config::AzureDevOpsProject;

fn sample_project() -> AzureDevOpsProject {
    serde_json::from_str(
        r#"{"organization":"org","project":"proj","interestRepositories":["missing"]}"#,
    )
    .unwrap()
}

#[test]
fn history_paging_continues_while_page_is_full_and_recent() {
    assert!(!should_stop_history_paging(
        500,
        500,
        Some(2_000),
        1_000,
        10,
        PR_HISTORY_MAX_COUNT
    ));
}

#[test]
fn history_paging_stops_on_partial_page() {
    assert!(should_stop_history_paging(
        120,
        500,
        Some(2_000),
        1_000,
        10,
        PR_HISTORY_MAX_COUNT
    ));
}

#[test]
fn history_paging_stops_once_oldest_item_in_page_predates_cutoff() {
    assert!(should_stop_history_paging(
        500,
        500,
        Some(500),
        1_000,
        10,
        PR_HISTORY_MAX_COUNT
    ));
}

#[test]
fn history_paging_stops_at_the_count_cap_even_if_still_recent() {
    assert!(should_stop_history_paging(
        500,
        500,
        Some(2_000),
        1_000,
        PR_HISTORY_MAX_COUNT,
        PR_HISTORY_MAX_COUNT
    ));
}

#[test]
fn history_paging_continues_when_no_page_item_has_a_parsable_date() {
    assert!(!should_stop_history_paging(
        500,
        500,
        None,
        1_000,
        10,
        PR_HISTORY_MAX_COUNT
    ));
}

#[test]
fn history_paging_respects_a_custom_max_count_smaller_than_the_default() {
    assert!(should_stop_history_paging(
        500,
        500,
        Some(2_000),
        1_000,
        50,
        50
    ));
    assert!(!should_stop_history_paging(
        500,
        500,
        Some(2_000),
        1_000,
        49,
        50
    ));
}

#[test]
fn resolve_interest_repository_ids_trims_and_deduplicates() {
    let repositories = vec![
        ("App".into(), "GUID-1".into()),
        ("Tools".into(), "guid-2".into()),
    ];
    let interest = vec![
        " app ".into(),
        "APP".into(),
        "".into(),
        "tools".into(),
        "missing".into(),
    ];
    assert_eq!(
        resolve_interest_repository_ids(&interest, &repositories),
        vec!["GUID-1", "guid-2"]
    );
    assert!(resolve_interest_repository_ids(&["missing".into()], &repositories).is_empty());
}

#[test]
fn history_url_uses_closed_time_range_and_min_time() {
    let url = pull_requests_url(
        &sample_project(),
        "completed",
        0,
        Some("repo-guid"),
        Some("2026-01-01T00:00:00Z"),
    );
    assert!(url.contains("searchCriteria.queryTimeRangeType=closed"));
    assert!(url.contains("searchCriteria.minTime=2026-01-01T00%3A00%3A00Z"));
    assert!(url.contains("searchCriteria.repositoryId=repo-guid"));
}

#[test]
fn unmatched_interest_repositories_returns_empty_instead_of_project_wide_fallback() {
    let repositories = vec![("Existing".into(), "guid-existing".into())];
    assert!(
        resolve_interest_repository_ids(&sample_project().interest_repositories, &repositories)
            .is_empty()
    );
    // closedDate があれば creationDate が古くても採用対象として扱う
    let item = serde_json::json!({
        "creationDate": "2020-01-01T00:00:00Z",
        "closedDate": "2026-01-01T00:00:00Z"
    });
    assert!(closed_date_unix_from(&item).unwrap() > 1_760_000_000);
}
