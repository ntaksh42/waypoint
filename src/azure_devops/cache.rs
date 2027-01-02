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
    /// 以下 6 つは SQLite へは書かない。`is_draft` 以降の 5 つは Active PR 前提の
    /// 導出フラグ (永続化するのは Completed/Abandoned の履歴だけ)、`source_branch`
    /// はライブ PR の表示・コピー (`Ctrl+Shift+C`) 用。
    pub(crate) source_branch: Option<String>,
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
                is_author INTEGER NOT NULL DEFAULT 0,
                is_reviewer INTEGER NOT NULL DEFAULT 0,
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
    // v1 のキャッシュをそのまま移行する。既に列があるエラーだけ無視し、
    // SQLITE_BUSY などの失敗は呼び出し元へ返して `SCHEMA_READY` を立てない。
    add_column_if_missing(
        connection,
        "ALTER TABLE candidates ADD COLUMN is_mine INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        connection,
        "ALTER TABLE candidates ADD COLUMN is_author INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        connection,
        "ALTER TABLE candidates ADD COLUMN is_reviewer INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        connection,
        "ALTER TABLE project_state ADD COLUMN work_items_delta_synced_at INTEGER",
    )?;
    // `az wit mine` 用に、同期で覚えた自分の uniqueName (`assignee.rs`)
    add_column_if_missing(
        connection,
        "ALTER TABLE identity ADD COLUMN unique_name TEXT",
    )?;
    Ok(())
}

fn add_column_if_missing(connection: &Connection, sql: &str) -> Result<(), String> {
    match connection.execute(sql, []) {
        Ok(_) => Ok(()),
        Err(error) if is_duplicate_column_error(&error) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn is_duplicate_column_error(error: &rusqlite::Error) -> bool {
    error
        .to_string()
        .to_ascii_lowercase()
        .contains("duplicate column name")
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
    replace_project_cache_conn(&mut connection, project, rows)
}

fn replace_project_cache_conn(
    connection: &mut Connection,
    project: &AzureDevOpsProject,
    rows: &[CachedRow],
) -> Result<(), String> {
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    // 'pipeline' / 'wit' はもう書かない (Pipeline は Live 検索のみ、Work
    // Item は DevDeck のキャッシュを読む) が、旧バージョンが残した行を
    // アップグレード後の最初の同期で確実に消すため IN 句には残す。
    transaction
        .execute(
            "DELETE FROM candidates
             WHERE organization = ?1 COLLATE NOCASE
               AND project = ?2 COLLATE NOCASE
               AND kind IN ('pr', 'pipeline', 'wit')",
            params![project.organization.trim(), project.project.trim()],
        )
        .map_err(|error| error.to_string())?;
    {
        // 行ごとに `execute` へ SQL 文字列を渡すと rusqlite が毎回 prepare
        // し直す。大量行では無視できないオーバーヘッドになるため、
        // ステートメントをループの外で 1 回だけ用意して使い回す。
        // 重複リポジトリ設定等で同一 PR が混ざっても失敗させないよう OR REPLACE。
        let mut statement = transaction
            .prepare(
                "INSERT OR REPLACE INTO candidates
                 (organization, project, kind, item_id, status, name, detail, url, is_mine, is_author, is_reviewer)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                    row.is_author as i64,
                    row.is_reviewer as i64,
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
    read_identity_conn(&connection, organization)
}

fn read_identity_conn(connection: &Connection, organization: &str) -> Option<String> {
    connection
        .query_row(
            "SELECT user_id FROM identity WHERE organization = ?1 COLLATE NOCASE LIMIT 1",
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
        let result = open_cache()
            .and_then(|mut connection| write_identity_conn(&mut connection, organization, user_id));
        match result {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(last_error.unwrap_or_else(|| "Could not save Azure DevOps identity.".to_string()))
}

fn write_identity_conn(
    connection: &mut Connection,
    organization: &str,
    user_id: &str,
) -> Result<(), String> {
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    let org = organization.trim();
    let existing: Option<(String, String)> = transaction
        .query_row(
            "SELECT organization, user_id FROM identity WHERE organization = ?1 COLLATE NOCASE LIMIT 1",
            params![org],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    match existing {
        Some((existing_org, existing_user_id)) => {
            // 別ユーザーへ切り替わったら古い unique_name を残さない (#325)
            let sql = if existing_user_id.eq_ignore_ascii_case(user_id) {
                "UPDATE identity SET user_id = ?2 WHERE organization = ?1"
            } else {
                "UPDATE identity SET user_id = ?2, unique_name = NULL WHERE organization = ?1"
            };
            transaction
                .execute(sql, params![existing_org, user_id])
                .map_err(|error| error.to_string())?;
        }
        None => {
            transaction
                .execute(
                    "INSERT INTO identity (organization, user_id) VALUES (?1, ?2)
                     ON CONFLICT(organization) DO UPDATE SET
                        unique_name = CASE
                            WHEN lower(identity.user_id) = lower(excluded.user_id)
                            THEN identity.unique_name
                            ELSE NULL
                        END,
                        user_id = excluded.user_id",
                    params![org, user_id],
                )
                .map_err(|error| error.to_string())?;
        }
    }
    transaction.commit().map_err(|error| error.to_string())
}

pub(crate) fn cache_path() -> Option<PathBuf> {
    dirs::config_dir().map(|path| path.join("waypoint").join(CACHE_FILE))
}

#[cfg(test)]
#[path = "cache_test.rs"]
mod tests;
