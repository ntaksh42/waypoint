//! `cache.rs` のテスト。

use super::*;

#[test]
fn read_only_connection_reads_existing_data_and_rejects_writes() {
    let path = std::env::temp_dir().join(format!(
        "waypoint-cache-readonly-{}-{}.db",
        std::process::id(),
        unix_timestamp()
    ));
    let connection = Connection::open(&path).unwrap();
    connection
        .execute("CREATE TABLE sample(value INTEGER NOT NULL)", [])
        .unwrap();
    connection
        .execute("INSERT INTO sample VALUES(42)", [])
        .unwrap();
    drop(connection);

    let connection = open_read_only_at(&path).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT value FROM sample", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        42
    );
    assert!(
        connection
            .execute("INSERT INTO sample VALUES(7)", [])
            .is_err()
    );
    drop(connection);
    std::fs::remove_file(path).unwrap();
}

fn temp_db(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "waypoint-cache-{name}-{}-{}.db",
        std::process::id(),
        unix_timestamp()
    ))
}

#[test]
fn replace_project_cache_replaces_case_insensitively_and_allows_duplicates() {
    let mut conn = Connection::open_in_memory().unwrap();
    init_schema(&conn).unwrap();
    let project: AzureDevOpsProject =
        serde_json::from_str(r#"{"organization":"Org","project":"Proj"}"#).unwrap();
    let row = |id: &str, name: &str| CachedRow {
        organization: "ORG".into(),
        project: "PROJ".into(),
        kind: "pr".into(),
        item_id: id.into(),
        status: "completed".into(),
        name: name.into(),
        detail: String::new(),
        url: String::new(),
        is_mine: false,
        is_author: false,
        is_reviewer: false,
        source_branch: None,
        is_draft: false,
        needs_my_review: false,
        waiting_for_others: false,
        ready_to_complete: false,
        is_stale: false,
    };
    replace_project_cache_conn(&mut conn, &project, &[row("1", "old")]).unwrap();
    let lower: AzureDevOpsProject =
        serde_json::from_str(r#"{"organization":"org","project":"proj"}"#).unwrap();
    replace_project_cache_conn(&mut conn, &lower, &[row("2", "first"), row("2", "second")])
        .unwrap();
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT item_id, name FROM candidates")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, vec![("2".into(), "second".into())]);
}

#[test]
fn write_identity_is_case_insensitive_and_resets_unique_name_on_user_switch() {
    let mut conn = Connection::open_in_memory().unwrap();
    init_schema(&conn).unwrap();
    write_identity_conn(&mut conn, "MyOrg", "USER-A").unwrap();
    conn.execute(
        "UPDATE identity SET unique_name = 'alice@example.com' WHERE organization = 'MyOrg'",
        [],
    )
    .unwrap();
    // 同一ユーザー (大文字小文字違い) なら unique_name を保持
    write_identity_conn(&mut conn, "myorg", "user-a").unwrap();
    assert_eq!(
        read_identity_conn(&conn, "MYORG").as_deref(),
        Some("user-a")
    );
    let kept: Option<String> = conn
        .query_row("SELECT unique_name FROM identity", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept.as_deref(), Some("alice@example.com"));
    // 別ユーザーへ切り替わったら NULL にリセット
    write_identity_conn(&mut conn, "MYORG", "user-b").unwrap();
    let reset: Option<String> = conn
        .query_row("SELECT unique_name FROM identity", [], |r| r.get(0))
        .unwrap();
    assert_eq!(reset, None);
}

#[test]
fn init_schema_propagates_non_duplicate_alter_errors() {
    let conn = Connection::open_in_memory().unwrap();
    assert!(!is_duplicate_column_error(&rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
        Some("database is locked".into()),
    )));
    assert!(is_duplicate_column_error(&rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
        Some("duplicate column name: is_mine".into()),
    )));
    assert!(add_column_if_missing(&conn, "ALTER TABLE missing ADD COLUMN x INT").is_err());
}

#[test]
fn init_schema_migrates_legacy_candidates_and_round_trips_author_and_reviewer() {
    let mut conn = Connection::open_in_memory().unwrap();
    // 旧スキーマ (is_author / is_reviewer 無し) を再現して移行を確認する
    conn.execute_batch(
        "CREATE TABLE candidates (
            organization TEXT NOT NULL,
            project TEXT NOT NULL,
            kind TEXT NOT NULL,
            item_id TEXT NOT NULL,
            status TEXT NOT NULL,
            name TEXT NOT NULL,
            detail TEXT NOT NULL,
            url TEXT NOT NULL,
            is_mine INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (organization, project, kind, item_id)
        );",
    )
    .unwrap();
    init_schema(&conn).unwrap();
    // 再実行しても duplicate column name で落ちないこと
    init_schema(&conn).unwrap();

    let project: AzureDevOpsProject =
        serde_json::from_str(r#"{"organization":"org","project":"proj"}"#).unwrap();
    let row = CachedRow {
        organization: "org".into(),
        project: "proj".into(),
        kind: "pr".into(),
        item_id: "42".into(),
        status: "completed".into(),
        name: "PR 42: Ship fix".into(),
        detail: String::new(),
        url: "https://dev.azure.com/org/proj/_git/app/pullrequest/42".into(),
        is_mine: true,
        is_author: true,
        is_reviewer: false,
        source_branch: Some("feature/fix".into()),
        is_draft: false,
        needs_my_review: false,
        waiting_for_others: false,
        ready_to_complete: false,
        is_stale: false,
    };
    replace_project_cache_conn(&mut conn, &project, &[row]).unwrap();
    let flags: (i64, i64, i64) = conn
        .query_row(
            "SELECT is_mine, is_author, is_reviewer FROM candidates WHERE item_id = '42'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(flags, (1, 1, 0));
}

#[test]
fn schema_is_initialized_once_and_again_when_the_file_disappears() {
    let path = temp_db("init-once");
    let ready = AtomicBool::new(false);
    let count_meta = |connection: &Connection| -> i64 {
        connection
            .query_row("SELECT COUNT(*) FROM cache_meta", [], |row| row.get(0))
            .unwrap()
    };

    let connection = open_at(&path, &ready).unwrap();
    assert_eq!(count_meta(&connection), 1);
    // 初期化済みなら 2 回目以降は書き込まない (行を消しても戻らない)
    connection.execute("DELETE FROM cache_meta", []).unwrap();
    drop(connection);
    let connection = open_at(&path, &ready).unwrap();
    assert_eq!(count_meta(&connection), 0);
    drop(connection);

    // ファイルが消えたら作り直す
    std::fs::remove_file(&path).unwrap();
    let connection = open_at(&path, &ready).unwrap();
    assert_eq!(count_meta(&connection), 1);
    drop(connection);
    let _ = std::fs::remove_file(&path);
}

/// `open_cache` 1 回の所要時間。初期化を毎回やっていた旧実装との比較用。
#[test]
#[ignore = "手動計測用"]
fn bench_open_cache() {
    let path = temp_db("bench");
    let ready = AtomicBool::new(false);
    let first = std::time::Instant::now();
    drop(open_at(&path, &ready).unwrap());
    println!(
        "  初回 (初期化込み) {:.3} ms",
        first.elapsed().as_secs_f64() * 1000.0
    );
    let start = std::time::Instant::now();
    for _ in 0..100 {
        drop(open_at(&path, &ready).unwrap());
    }
    println!(
        "  2 回目以降 {:.3} ms/回",
        start.elapsed().as_secs_f64() * 10.0
    );
    let start = std::time::Instant::now();
    for _ in 0..100 {
        // 旧実装 = 毎回初期化
        ready.store(false, Ordering::Release);
        drop(open_at(&path, &ready).unwrap());
    }
    println!(
        "  毎回初期化 (旧) {:.3} ms/回",
        start.elapsed().as_secs_f64() * 10.0
    );
    let _ = std::fs::remove_file(&path);
}
