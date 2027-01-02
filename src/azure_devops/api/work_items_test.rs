//! `api/work_items.rs` のテスト。

use super::*;

fn project(interest_areas: Vec<String>) -> AzureDevOpsProject {
    AzureDevOpsProject {
        organization: "org".to_string(),
        project: "project".to_string(),
        aliases: Vec::new(),
        priority: 0,
        include_pull_requests: true,
        include_pipelines: true,
        include_work_items: true,
        interest_areas,
        interest_iterations: Vec::new(),
        interest_repositories: Vec::new(),
    }
}

#[test]
fn open_and_closed_wiql_partition_closed_states_with_shared_scope() {
    let project = project(vec!["Waypoint\\Launcher".to_string()]);
    let open = open_work_items_wiql(&project);
    let closed = closed_work_items_wiql(&project);

    assert_eq!(
        open,
        "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = 'project' AND ([System.AreaPath] UNDER 'Waypoint\\Launcher') AND [System.State] NOT IN ('Closed', 'Done', 'Removed') ORDER BY [System.ChangedDate] DESC"
    );
    assert_eq!(
        closed,
        "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = 'project' AND ([System.AreaPath] UNDER 'Waypoint\\Launcher') AND [System.State] IN ('Closed', 'Done', 'Removed') ORDER BY [System.ChangedDate] DESC"
    );
}

#[test]
fn open_work_items_wiql_filters_by_interest_areas() {
    let wiql = open_work_items_wiql(&project(vec![
        "Waypoint\\Launcher".to_string(),
        "Waypoint\\Search".to_string(),
    ]));
    assert!(wiql.contains("[System.AreaPath] UNDER 'Waypoint\\Launcher'"));
    assert!(wiql.contains("[System.AreaPath] UNDER 'Waypoint\\Search'"));
    assert!(wiql.contains(" OR "));
}

#[test]
fn fetch_recent_work_item_ids_skips_closed_when_open_fills_budget() {
    let mut calls = Vec::new();
    let ids = fetch_recent_work_item_ids_with(&project(Vec::new()), 3, |wiql, top| {
        calls.push((wiql.to_string(), top));
        Ok(vec![10, 20, 30])
    })
    .unwrap();

    assert_eq!(ids, vec![10, 20, 30]);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, 3);
    assert!(calls[0].0.contains("NOT IN"));
}

#[test]
fn fetch_recent_work_item_ids_splits_remaining_budget_and_deduplicates() {
    let mut calls = Vec::new();
    let ids = fetch_recent_work_item_ids_with(&project(Vec::new()), 5, |wiql, top| {
        calls.push((wiql.to_string(), top));
        if wiql.contains("NOT IN") {
            Ok(vec![1, 2, 2, 3])
        } else {
            Ok(vec![3, 4, 5])
        }
    })
    .unwrap();

    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1, 5);
    assert_eq!(calls[1].1, 2);
    assert!(calls[1].0.contains(" IN ('Closed', 'Done', 'Removed')"));
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);
}

#[test]
fn work_item_id_wiql_matches_the_id_exactly_within_the_project() {
    assert_eq!(
        work_item_id_wiql(&project(Vec::new()), "12345"),
        "SELECT [System.Id] FROM WorkItems WHERE [System.Id] = 12345 AND [System.TeamProject] = 'project'"
    );
}

#[test]
fn wiql_escape_doubles_single_quotes() {
    assert_eq!(wiql_escape("O'Brien\\Team"), "O''Brien\\Team");
}

#[test]
fn recent_activity_cutoff_uses_iso_dates() {
    assert_eq!(date_from_unix_days(0), "1970-01-01");
    assert_eq!(date_from_unix_days(20_147), "2025-02-28");
}

#[test]
fn open_work_items_wiql_filters_by_interest_iterations() {
    let mut project = project(Vec::new());
    project.interest_iterations = vec!["Waypoint\\Sprint 1".to_string()];
    let wiql = open_work_items_wiql(&project);
    assert!(wiql.contains("[System.IterationPath] UNDER 'Waypoint\\Sprint 1'"));
}

#[test]
fn recent_activity_ids_accepts_the_rest_collection_shape_and_applies_the_window() {
    let activity = json!({ "value": [
        { "id": 1, "teamProject": "Waypoint", "activityDate": "2026-06-11T00:00:00Z" },
        { "id": 2, "teamProject": "Other", "activityDate": "2026-06-11T00:00:00Z" },
        { "id": 3, "teamProject": "Waypoint", "activityDate": "2026-06-09T23:59:59Z" }
    ]});
    assert_eq!(
        recent_activity_ids(&activity, "waypoint", "2026-06-10"),
        [1]
    );
}
