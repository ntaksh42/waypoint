//! 毎回の同期では取り直さないもの (PR 履歴と Work Item の種別) の実行間隔。
//!
//! Quick Launch を開くたびに同期が走り得るので、通信が多く変化の少ない対象は
//! 前回の成功時刻を `azure_devops.db` に残して間隔を空ける。

use rusqlite::{Connection, params};

use crate::config::AzureDevOpsProject;

use super::cache::open_cache;
use super::convert::unix_timestamp;

/// 12 時間のタイマーの回で確実に対象になるよう、同期の所要時間ぶん短くする。
const INTERVAL_SECS: i64 = 12 * 60 * 60 - 10 * 60;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Target {
    PullRequestHistory,
    WorkItemTypes,
}

impl Target {
    fn key(self) -> &'static str {
        match self {
            Self::PullRequestHistory => "pr_history",
            Self::WorkItemTypes => "work_item_types",
        }
    }

    /// 取得対象を決める設定。前回から変わっていれば間隔を待たない。
    fn scope(self, project: &AzureDevOpsProject) -> String {
        match self {
            Self::PullRequestHistory => {
                let mut repositories: Vec<_> = project
                    .interest_repositories
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                repositories.sort();
                format!(
                    "{}\n{}",
                    project.include_pull_requests,
                    repositories.join("\n")
                )
            }
            Self::WorkItemTypes => String::new(),
        }
    }
}

/// 取り直す時期か。記録を読めないときは取り直す。
pub(crate) fn is_due(target: Target, project: &AzureDevOpsProject) -> bool {
    open_cache().map_or(true, |connection| {
        is_due_at(&connection, target, project, unix_timestamp())
    })
}

/// 取得に成功したことを記録する。
pub(crate) fn mark_done(target: Target, project: &AzureDevOpsProject) -> Result<(), String> {
    mark_done_at(&open_cache()?, target, project, unix_timestamp())
}

fn is_due_at(
    connection: &Connection,
    target: Target,
    project: &AzureDevOpsProject,
    now: i64,
) -> bool {
    let last = connection.query_row(
        "SELECT scope, synced_at FROM periodic_sync
         WHERE organization = ?1 COLLATE NOCASE AND project = ?2 COLLATE NOCASE AND target = ?3",
        params![
            project.organization.trim(),
            project.project.trim(),
            target.key()
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    );
    last.map_or(true, |(scope, synced_at)| {
        // 時計が戻った場合も取り直す
        scope != target.scope(project) || !(0..INTERVAL_SECS).contains(&(now - synced_at))
    })
}

fn mark_done_at(
    connection: &Connection,
    target: Target,
    project: &AzureDevOpsProject,
    now: i64,
) -> Result<(), String> {
    connection
        .execute(
            "INSERT OR REPLACE INTO periodic_sync
             (organization, project, target, scope, synced_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project.organization.trim(),
                project.project.trim(),
                target.key(),
                target.scope(project),
                now
            ],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_is_due_again_after_the_interval_or_a_scope_change() {
        let connection = Connection::open_in_memory().unwrap();
        super::super::cache::init_schema(&connection).unwrap();
        let mut project: AzureDevOpsProject =
            serde_json::from_str(r#"{"organization":"org","project":"proj"}"#).unwrap();
        let history = Target::PullRequestHistory;
        let due = |project: &AzureDevOpsProject, now| is_due_at(&connection, history, project, now);
        assert!(due(&project, 1_000));

        mark_done_at(&connection, history, &project, 1_000).unwrap();
        assert!(!due(&project, 1_000));
        assert!(!due(&project, 1_000 + INTERVAL_SECS - 1));
        assert!(due(&project, 1_000 + INTERVAL_SECS));
        assert!(due(&project, 999));
        assert!(is_due_at(
            &connection,
            Target::WorkItemTypes,
            &project,
            1_000
        ));

        project.interest_repositories = vec!["repo".into()];
        assert!(due(&project, 1_000));
    }
}
