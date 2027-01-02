//! `mod.rs` のテスト。

use super::*;

#[test]
fn pull_request_status_filters_are_exact() {
    assert!(PullRequestStatus::Active.matches("active"));
    assert!(PullRequestStatus::Completed.matches("completed"));
    assert!(!PullRequestStatus::Completed.matches("abandoned"));
    assert!(PullRequestStatus::All.matches("anything"));
}

/// `az pr live 45` のように未同期・監視対象外プロジェクトの Active な
/// PR を検索したとき、live 検索が active を叩かないと絶対にヒットし
/// ない (キャッシュに全件あるはずという前提はライブ検索の存在意義と
/// 矛盾する)。回帰防止。
#[test]
fn live_search_statuses_include_active_so_live_search_can_actually_find_it() {
    assert_eq!(
        PullRequestStatus::All.live_search_statuses(),
        &["active", "completed", "abandoned"]
    );
    assert_eq!(
        PullRequestStatus::Active.live_search_statuses(),
        &["active"]
    );
}

#[test]
fn cache_status_label_reports_staleness_and_failures() {
    let label = cache_status_label(&CacheStatus {
        refreshed_at: Some(unix_timestamp().saturating_sub(120)),
        failed_projects: 1,
        last_error: Some("forbidden".to_string()),
        refresh_in_progress: false,
    });
    assert!(label.contains("2m ago"));
    assert!(label.contains("1 project(s) failed"));
}

#[test]
fn prune_cache_cleans_periodic_sync_and_work_item_types_case_insensitively() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    cache::init_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO periodic_sync (organization, project, target, scope, synced_at)
         VALUES ('Org', 'Keep', 'pr_history', '', 1), ('org', 'Drop', 'pr_history', '', 1);
         INSERT INTO work_item_types (organization, project, name, color, icon)
         VALUES ('ORG', 'keep', 'Bug', 'CC293D', NULL), ('org', 'drop', 'Task', '009CCC', NULL);",
    )
    .unwrap();
    let settings: AzureDevOpsSettings = serde_json::from_str(
        r#"{"enabled":true,"projects":[{"organization":"org","project":"keep"}]}"#,
    )
    .unwrap();
    prune_cache_conn(&conn, &settings).unwrap();
    let periodic_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM periodic_sync", [], |row| row.get(0))
        .unwrap();
    let wit_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM work_item_types", [], |row| row.get(0))
        .unwrap();
    assert_eq!(periodic_count, 1);
    assert_eq!(wit_count, 1);
}

#[test]
fn list_projects_stops_after_partial_page_and_follows_continuation_token() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for (header, body) in [
            (
                "x-ms-continuationtoken: page2\r\n",
                r#"{"value":[{"name":"Alpha"}]}"#,
            ),
            ("", r#"{"value":[{"name":"Beta"}]}"#),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut b = [0u8; 1];
            while !req.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut b).unwrap();
                req.push(b[0]);
            }
            requests.push(String::from_utf8_lossy(&req).to_string());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{header}Connection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        }
        requests
    });

    let client = http_client().unwrap();
    let names = list_projects_from_base(&client, &format!("http://{address}"), "pat").unwrap();
    let requests = server.join().unwrap();
    assert_eq!(names, vec!["Alpha", "Beta"]);
    assert_eq!(requests.len(), 2);
    assert!(requests[1].contains("continuationToken=page2"));
}
