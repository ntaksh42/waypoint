//! SQLite キャッシュの読み書き。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};

use crate::config::AzureDevOpsProject;

use super::convert::unix_timestamp;

const CACHE_FILE: &str = "azure_devops.db";

#[derive(Debug)]
pub(crate) struct CachedRow {
    pub(crate) organization: String,
    pub(crate) project: String,
    pub(crate) kind: String,
    pub(crate) item_id: String,
    pub(crate) status: String,
    pub(crate) name: String,
    pub(crate) detail: String,
    pub(crate) url: String,
    pub(crate) is_mine: bool,
    pub(crate) is_author: bool,
    pub(crate) is_reviewer: bool,
    /// 以下 5 つは PR の JSON から導出する絞り込み用フラグ。SQLite へは
    /// 書かない (永続化するのは Completed/Abandoned の履歴だけで、どれも
    /// Active 前提のため常に false になる)。ライブ検索 (`az pr` の
    /// `Ctrl+Enter`) が `PullRequestFilter` をキャッシュ検索と同じ条件で
    /// 適用できるようにするために持つ。
    pub(crate) is_draft: bool,
    pub(crate) needs_my_review: bool,
    pub(crate) waiting_for_others: bool,
    pub(crate) ready_to_complete: bool,
    pub(crate) is_stale: bool,
}

/// スキーマの初期化・移行を済ませたか。開くたびに実行すると、読み取りしか
/// しない呼び出しまで書き込みロックを取り (`INSERT OR REPLACE`)、移行済みなら
/// 必ず失敗する `ALTER` も走る。プロセスで 1 回にする。
static SCHEMA_READY: AtomicBool = AtomicBool::new(false);

pub(crate) fn open_cache() -> Result<Connection, String> {
    let path = cache_path().ok_or_else(|| "AppData path is unavailable.".to_string())?;
    open_at(&path, &SCHEMA_READY)
}

fn open_at(path: &Path, schema_ready: &AtomicBool) -> Result<Connection, String> {
    // ファイルが消えていたら (利用者が削除した等) 初期化済みとは見なさない
    let existed = path.exists();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let connection = Connection::open(path).map_err(|error| error.to_string())?;
    // 複数プロジェクトを thread::scope で並列同期するため、コミットが
    // 重なると既定 (待機なし) では SQLITE_BUSY になりうる。ロック解放を
    // 待つようにして間欠的な同期失敗を防ぐ。
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| error.to_string())?;
    if existed && schema_ready.load(Ordering::Acquire) {
        return Ok(connection);
    }
    init_schema(&connection)?;
    schema_ready.store(true, Ordering::Release);
    Ok(connection)
}

pub(super) fn init_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS candidates (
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
            );
            CREATE TABLE IF NOT EXISTS project_state (
                organization TEXT NOT NULL,
                project TEXT NOT NULL,
                refreshed_at INTEGER,
                last_error TEXT,
                work_items_delta_synced_at INTEGER,
                PRIMARY KEY (organization, project)
            );
            CREATE TABLE IF NOT EXISTS cache_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS identity (
                organization TEXT PRIMARY KEY,
                user_id TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS work_item_types (
                organization TEXT NOT NULL,
                project TEXT NOT NULL,
                name TEXT NOT NULL,
                color TEXT NOT NULL,
                icon TEXT,
                PRIMARY KEY (organization, project, name)
            );
            CREATE TABLE IF NOT EXISTS periodic_sync (
                organization TEXT NOT NULL,
                project TEXT NOT NULL,
                target TEXT NOT NULL,
                scope TEXT NOT NULL,
                synced_at INTEGER NOT NULL,
                PRIMARY KEY (organization, project, target)
            );
            INSERT OR REPLACE INTO cache_meta (key, value) VALUES ('schema_version', '2');",
        )
        .map_err(|error| error.to_string())?;
    // v1 のキャッシュをそのまま移行する。既に列がある場合のエラーは無視する。
    let _ = connection.execute(
        "ALTER TABLE candidates ADD COLUMN is_mine INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = connection.execute(
        "ALTER TABLE project_state ADD COLUMN work_items_delta_synced_at INTEGER",
        [],
    );
    // `az wit mine` 用に、同期で覚えた自分の uniqueName (`assignee.rs`)
    let _ = connection.execute("ALTER TABLE identity ADD COLUMN unique_name TEXT", []);
    Ok(())
}

pub(crate) fn open_cache_read_only() -> Result<Connection, String> {
    let path = cache_path().ok_or_else(|| "AppData path is unavailable.".to_string())?;
    open_read_only_at(&path)
}

fn open_read_only_at(path: &Path) -> Result<Connection, String> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| error.to_string())?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| error.to_string())?;
    Ok(connection)
}

pub(crate) fn replace_project_cache(
    project: &AzureDevOpsProject,
    rows: &[CachedRow],
) -> Result<(), String> {
    let mut connection = open_cache()?;
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    // 'pipeline' / 'wit' はもう書かない (Pipeline は Live 検索のみ、Work
    // Item は DevDeck のキャッシュを読む) が、旧バージョンが残した行を
    // アップグレード後の最初の同期で確実に消すため IN 句には残す。
    transaction
        .execute(
            "DELETE FROM candidates
             WHERE organization = ?1 AND project = ?2 AND kind IN ('pr', 'pipeline', 'wit')",
            params![project.organization.trim(), project.project.trim()],
        )
        .map_err(|error| error.to_string())?;
    {
        // 行ごとに `execute` へ SQL 文字列を渡すと rusqlite が毎回 prepare
        // し直す。大量行では無視できないオーバーヘッドになるため、
        // ステートメントをループの外で 1 回だけ用意して使い回す。
        let mut statement = transaction
            .prepare(
                "INSERT INTO candidates
                 (organization, project, kind, item_id, status, name, detail, url, is_mine)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(|error| error.to_string())?;
        for row in rows {
            statement
                .execute(params![
                    row.organization,
                    row.project,
                    row.kind,
                    row.item_id,
                    row.status,
                    row.name,
                    row.detail,
                    row.url,
                    row.is_mine as i64,
                ])
                .map_err(|error| error.to_string())?;
        }
    }
    transaction.commit().map_err(|error| error.to_string())
}

/// フル同期の成功を記録する。
pub(crate) fn record_project_success(project: &AzureDevOpsProject) -> Result<(), String> {
    let connection = open_cache()?;
    let now = unix_timestamp();
    connection
        .execute(
            "INSERT INTO project_state (organization, project, refreshed_at, last_error)
             VALUES (?1, ?2, ?3, NULL)
             ON CONFLICT(organization, project) DO UPDATE SET
                refreshed_at = excluded.refreshed_at,
                last_error = NULL",
            params![project.organization.trim(), project.project.trim(), now],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn record_project_error(
    project: &AzureDevOpsProject,
    error: &str,
) -> Result<(), String> {
    let connection = open_cache()?;
    connection
        .execute(
            "INSERT INTO project_state (organization, project, refreshed_at, last_error)
             VALUES (?1, ?2, NULL, ?3)
             ON CONFLICT(organization, project) DO UPDATE SET last_error = excluded.last_error",
            params![project.organization.trim(), project.project.trim(), error],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// The authenticated user's identity GUID for `organization`, resolved by
/// `current_user_id` on some earlier sync and cached here so the synchronous
/// read path (`cached_candidates`, no network access allowed) can compute
/// "is this mine" against the shared cache without an API call.
pub(crate) fn read_identity(organization: &str) -> Option<String> {
    let connection = open_cache_read_only().ok()?;
    connection
        .query_row(
            "SELECT user_id FROM identity WHERE organization = ?1",
            params![organization.trim()],
            |row| row.get(0),
        )
        .ok()
}

pub(crate) fn write_identity(organization: &str, user_id: &str) -> Result<(), String> {
    let mut last_error = None;
    // 起動直後は複数プロジェクトの同期が同時にこの DB を初期化する。
    // identity は reviewer のキャッシュ絞り込みに必須なので、短い競合で
    // 失わないよう再試行する。
    for _ in 0..3 {
        let result = (|| {
            let connection = open_cache()?;
            connection
                .execute(
                    "INSERT INTO identity (organization, user_id) VALUES (?1, ?2)
                     ON CONFLICT(organization) DO UPDATE SET user_id = excluded.user_id",
                    params![organization.trim(), user_id],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })();
        match result {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(last_error.unwrap_or_else(|| "Could not save Azure DevOps identity.".to_string()))
}

pub(crate) fn cache_path() -> Option<PathBuf> {
    dirs::config_dir().map(|path| path.join("waypoint").join(CACHE_FILE))
}

#[cfg(test)]
mod tests {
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
}
