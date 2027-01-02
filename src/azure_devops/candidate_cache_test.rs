//! `candidate_cache.rs` のテスト。

use super::*;
use crate::azure_devops::{CachedCandidateGroups, Candidate, Kind, try_cached_candidate_groups};
use crate::config::AzureDevOpsSettings;

fn candidate(kind: Kind, name: &str) -> Candidate {
    Candidate {
        work_item_type: None,
        kind,
        status: String::new(),
        name: name.into(),
        detail: "Azure DevOps — org/project".into(),
        branch: None,
        url: "https://dev.azure.com/org/project".into(),
        organization: "org".into(),
        project: "project".into(),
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
    }
}

#[test]
fn candidate_group_result_keeps_both_groups_when_cache_is_healthy() {
    let pull_requests = vec![candidate(Kind::PullRequest, "PR 1")];
    let work_items = vec![candidate(Kind::WorkItem, "42: Fix")];
    let groups =
        finish_candidate_groups(Ok((pull_requests.clone(), work_items.clone())), vec![]).unwrap();
    assert_eq!(groups.pull_requests, pull_requests);
    assert_eq!(groups.work_items, work_items);
}

#[test]
fn candidate_group_result_reports_shared_cache_failure() {
    let result = finish_candidate_groups(Err("shared cache unavailable".into()), vec![]);
    assert_eq!(result.unwrap_err(), "shared cache unavailable");
}

#[test]
fn checked_candidate_groups_are_reexported_by_azure_devops() {
    let _: fn(&AzureDevOpsSettings) -> Result<CachedCandidateGroups, String> =
        try_cached_candidate_groups;
}

fn test_settings() -> AzureDevOpsSettings {
    serde_json::from_str(r#"{"enabled":true,"projects":[{"organization":"org","project":"proj"}]}"#)
        .unwrap()
}

#[test]
fn reviewer_query_error_marks_shared_cache_unhealthy() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE pull_requests (
            organization TEXT NOT NULL, project TEXT NOT NULL, repository_id TEXT NOT NULL,
            repository_name TEXT NOT NULL, pull_request_id INTEGER NOT NULL, title TEXT NOT NULL,
            status TEXT NOT NULL, created_by TEXT, created_by_id TEXT, creation_date TEXT NOT NULL,
            source_ref_name TEXT NOT NULL, target_ref_name TEXT NOT NULL,
            is_draft INTEGER NOT NULL DEFAULT 0, web_url TEXT,
            PRIMARY KEY (organization, repository_id, pull_request_id)
        );",
    )
    .unwrap();
    let (_, healthy) =
        read_candidate_groups_with_identity(&conn, &test_settings(), |_| Some("me".into()));
    assert!(!healthy);
}

#[test]
fn missing_web_url_falls_back_for_prs_and_work_items_and_matches_guids_case_insensitively() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE pull_requests (
            organization TEXT NOT NULL, project TEXT NOT NULL, repository_id TEXT NOT NULL,
            repository_name TEXT NOT NULL, pull_request_id INTEGER NOT NULL, title TEXT NOT NULL,
            status TEXT NOT NULL, created_by TEXT, created_by_id TEXT, creation_date TEXT NOT NULL,
            source_ref_name TEXT NOT NULL, target_ref_name TEXT NOT NULL,
            is_draft INTEGER NOT NULL DEFAULT 0, web_url TEXT,
            PRIMARY KEY (organization, repository_id, pull_request_id)
        );
        CREATE TABLE pull_request_reviewers (
            organization TEXT NOT NULL, project TEXT NOT NULL, repository_id TEXT NOT NULL,
            pull_request_id INTEGER NOT NULL, reviewer_id TEXT NOT NULL, vote INTEGER NOT NULL,
            is_required INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (organization, project, repository_id, pull_request_id, reviewer_id)
        );
        CREATE TABLE work_items (
            organization TEXT NOT NULL, project TEXT NOT NULL, id INTEGER NOT NULL,
            title TEXT NOT NULL, work_item_type TEXT, state TEXT, assigned_to TEXT,
            assigned_to_unique_name TEXT, changed_date TEXT, web_url TEXT, tags TEXT,
            PRIMARY KEY (organization, id)
        );",
    )
    .unwrap();
    shared_cache::write_pull_requests(
        &mut conn,
        "org",
        "proj",
        &[
            shared_cache::SharedPullRequest {
                repository_id: "REPO-GUID".into(),
                repository_name: "app".into(),
                pull_request_id: 7,
                title: "Ready".into(),
                status: "active".into(),
                created_by: Some("Alice".into()),
                created_by_id: Some("USER-GUID".into()),
                creation_date: "2026-01-01T00:00:00Z".into(),
                source_ref_name: "refs/heads/feat".into(),
                target_ref_name: "refs/heads/main".into(),
                is_draft: false,
                web_url: None,
            },
            shared_cache::SharedPullRequest {
                repository_id: "REPO-GUID".into(),
                repository_name: "app".into(),
                pull_request_id: 8,
                title: "Draft".into(),
                status: "active".into(),
                created_by: Some("Alice".into()),
                created_by_id: Some("USER-GUID".into()),
                creation_date: "2026-01-01T00:00:00Z".into(),
                source_ref_name: "refs/heads/draft".into(),
                target_ref_name: "refs/heads/main".into(),
                is_draft: true,
                web_url: None,
            },
        ],
        &[
            shared_cache::SharedReviewer {
                repository_id: "repo-guid".into(),
                pull_request_id: 7,
                reviewer_id: "user-guid".into(),
                vote: 0,
                is_required: true,
            },
            shared_cache::SharedReviewer {
                repository_id: "repo-guid".into(),
                pull_request_id: 8,
                reviewer_id: "user-guid".into(),
                vote: 0,
                is_required: true,
            },
        ],
    )
    .unwrap();
    shared_cache::write_work_items(
        &mut conn,
        "org",
        "proj",
        &[shared_cache::SharedWorkItem {
            id: 42,
            title: "Item".into(),
            work_item_type: Some("Bug".into()),
            state: Some("Active".into()),
            assigned_to: None,
            assigned_to_unique_name: None,
            changed_date: None,
            web_url: None,
            tags: None,
        }],
    )
    .unwrap();

    let ((prs, items), healthy) =
        read_candidate_groups_with_identity(&conn, &test_settings(), |_| Some("user-guid".into()));
    assert!(healthy);
    assert_eq!(prs.len(), 2);
    let ready = prs.iter().find(|pr| pr.name.starts_with("PR 7:")).unwrap();
    let draft = prs.iter().find(|pr| pr.name.starts_with("PR 8:")).unwrap();
    assert_eq!(
        ready.url,
        "https://dev.azure.com/org/proj/_git/app/pullrequest/7"
    );
    assert!(ready.is_author && ready.is_reviewer && ready.needs_my_review);
    assert!(ready.waiting_for_others);
    assert!(!draft.needs_my_review && !draft.waiting_for_others && !draft.ready_to_complete);
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].url,
        "https://dev.azure.com/org/proj/_workitems/edit/42"
    );
}

#[test]
fn pr_history_candidates_restore_author_and_reviewer_flags() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    super::super::cache::init_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO candidates
            (organization, project, kind, item_id, status, name, detail, url, is_mine, is_author, is_reviewer)
         VALUES
            ('org', 'proj', 'pr', '10', 'completed', 'PR 10: Authored', '', 'https://dev.azure.com/org/proj/_git/app/pullrequest/10', 1, 1, 0),
            ('org', 'proj', 'pr', '11', 'abandoned', 'PR 11: Reviewed', '', 'https://dev.azure.com/org/proj/_git/app/pullrequest/11', 1, 0, 1),
            ('org', 'proj', 'pr', '12', 'completed', 'PR 12: Both', '', 'https://dev.azure.com/org/proj/_git/app/pullrequest/12', 1, 1, 1);",
    )
    .unwrap();

    let prs = pr_history_candidates_from_conn(&conn, &test_settings());
    assert_eq!(prs.len(), 3);
    let authored = prs.iter().find(|pr| pr.name.starts_with("PR 10:")).unwrap();
    let reviewed = prs.iter().find(|pr| pr.name.starts_with("PR 11:")).unwrap();
    let both = prs.iter().find(|pr| pr.name.starts_with("PR 12:")).unwrap();
    assert!(authored.is_mine && authored.is_author && !authored.is_reviewer);
    assert!(reviewed.is_mine && !reviewed.is_author && reviewed.is_reviewer);
    assert!(both.is_mine && both.is_author && both.is_reviewer);
}

#[test]
fn pr_history_candidates_fall_back_gracefully_on_unmigrated_schema() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE candidates (
            organization TEXT NOT NULL, project TEXT NOT NULL, kind TEXT NOT NULL,
            item_id TEXT NOT NULL, status TEXT NOT NULL, name TEXT NOT NULL,
            detail TEXT NOT NULL, url TEXT NOT NULL, is_mine INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (organization, project, kind, item_id)
        );
        INSERT INTO candidates VALUES
            ('org', 'proj', 'pr', '20', 'completed', 'PR 20: Legacy', '', 'https://dev.azure.com/org/proj/_git/app/pullrequest/20', 1);",
    )
    .unwrap();

    let prs = pr_history_candidates_from_conn(&conn, &test_settings());
    assert_eq!(prs.len(), 1);
    assert!(prs[0].is_mine);
    assert!(!prs[0].is_author);
    assert!(!prs[0].is_reviewer);
}
