use std::collections::HashMap;

use crate::config::AzureDevOpsSettings;

use super::cache::{CachedRow, open_cache_read_only, read_identity};
use super::convert::{parse_rfc3339_unix, project_key, unix_timestamp, valid_project};
use super::{Candidate, Kind, shared_cache};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CachedCandidateGroups {
    pub(crate) pull_requests: Vec<Candidate>,
    pub(crate) work_items: Vec<Candidate>,
}

/// Active PR 候補。共有キャッシュ (`shared_cache`) を読む。フレッシュで
/// なければ waypoint 自身がバックグラウンドで更新する
/// (`api.rs::refresh_project`) ので、ここは常に「今ある内容」を返すだけ。
pub fn cached_candidates(settings: &AzureDevOpsSettings) -> Vec<Candidate> {
    cached_candidate_groups(settings).0
}

/// waypoint 自身が保持する PR 履歴 (Completed/Abandoned、過去 90 日ぶん)。
/// DevDeck は Active PR しか同期しないので、この分だけは重複しておらず
/// waypoint 側のキャッシュのまま残す (`api.rs::fetch_pull_requests` 参照)。
/// 読めなければ空で続行する。読み取り専用接続を使い、waypoint 自身の
/// バックグラウンド同期の書き込みと競合しない。
fn pr_history_candidates(settings: &AzureDevOpsSettings) -> Vec<Candidate> {
    let Ok(connection) = open_cache_read_only() else {
        return Vec::new();
    };
    pr_history_candidates_from_conn(&connection, settings)
}

fn pr_history_candidates_from_conn(
    connection: &rusqlite::Connection,
    settings: &AzureDevOpsSettings,
) -> Vec<Candidate> {
    let rows = match read_pr_history_rows(connection) {
        Ok(rows) => rows,
        Err(_) => return Vec::new(),
    };

    let configured: HashMap<_, _> = settings
        .projects
        .iter()
        .filter(|project| valid_project(project) && project.include_pull_requests)
        .map(|project| {
            (
                project_key(&project.organization, &project.project),
                (project.aliases.clone(), project.priority),
            )
        })
        .collect();
    rows.into_iter()
        .filter_map(|row| {
            let (aliases, priority) = configured
                .get(&project_key(&row.organization, &row.project))?
                .clone();
            Some(Candidate {
                work_item_type: None,
                kind: Kind::PullRequest,
                status: row.status,
                name: row.name,
                detail: row.detail,
                branch: None,
                url: row.url,
                organization: row.organization,
                project: row.project,
                aliases,
                priority,
                is_mine: row.is_mine,
                is_author: row.is_author,
                is_reviewer: row.is_reviewer,
                needs_my_review: false,
                waiting_for_others: false,
                is_draft: false,
                ready_to_complete: false,
                is_stale: false,
            })
        })
        .collect()
}

/// PR 履歴行を読む。未移行の読み取り専用 DB で `is_author` / `is_reviewer`
/// 列がまだ無い場合は、0 (false) 扱いの旧クエリへフォールバックする。
fn read_pr_history_rows(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<CachedRow>> {
    let map_row = |row: &rusqlite::Row<'_>, with_roles: bool| {
        Ok(CachedRow {
            organization: row.get(0)?,
            project: row.get(1)?,
            kind: row.get(2)?,
            item_id: row.get(3)?,
            status: row.get(4)?,
            name: row.get(5)?,
            detail: row.get(6)?,
            url: row.get(7)?,
            is_mine: row.get::<_, i64>(8)? != 0,
            is_author: with_roles && row.get::<_, i64>(9)? != 0,
            is_reviewer: with_roles && row.get::<_, i64>(10)? != 0,
            source_branch: None,
            // Completed/Abandoned の履歴だけを持つテーブルなので、
            // Active 前提の導出フラグはすべて false で正しい。
            is_draft: false,
            needs_my_review: false,
            waiting_for_others: false,
            ready_to_complete: false,
            is_stale: false,
        })
    };
    if let Ok(mut statement) = connection.prepare(
        "SELECT organization, project, kind, item_id, status, name, detail, url, is_mine, is_author, is_reviewer
         FROM candidates WHERE kind = 'pr'",
    ) {
        return statement
            .query_map([], |row| map_row(row, true))?
            .collect();
    }
    let mut statement = connection.prepare(
        "SELECT organization, project, kind, item_id, status, name, detail, url, is_mine
         FROM candidates WHERE kind = 'pr'",
    )?;
    statement
        .query_map([], |row| map_row(row, false))?
        .collect()
}

/// Work Item 候補。共有キャッシュ (`shared_cache`) を読む
/// (`az wit live` はライブ検索で API を直接叩くので対象外)。
/// 読めなければ空で続行する。
pub fn cached_work_item_candidates(settings: &AzureDevOpsSettings) -> Vec<Candidate> {
    cached_candidate_groups(settings).1
}

/// Active PR と Work Item を共有キャッシュ (`shared_cache`) の同じ接続から
/// まとめて読む (接続を開き直すコストを 1 回で済ませる)。失敗時は互換 API
/// として従来どおり waypoint 自身の PR 履歴だけへフォールバックする。
pub(crate) fn cached_candidate_groups(
    settings: &AzureDevOpsSettings,
) -> (Vec<Candidate>, Vec<Candidate>) {
    match try_cached_candidate_groups(settings) {
        Ok(groups) => (groups.pull_requests, groups.work_items),
        Err(_) => (pr_history_candidates(settings), Vec::new()),
    }
}

/// 共有キャッシュの候補群を読み、クエリ失敗を呼び出し元へ明示する。
pub(crate) fn try_cached_candidate_groups(
    settings: &AzureDevOpsSettings,
) -> Result<CachedCandidateGroups, String> {
    if !settings.enabled {
        return Ok(CachedCandidateGroups::default());
    }
    let shared = shared_cache::with_cached_connection(|connection| {
        let (groups, healthy) = read_candidate_groups(connection, settings);
        (
            healthy
                .then_some(groups)
                .ok_or_else(|| "Azure shared cache query failed.".to_string()),
            healthy,
        )
    })??;
    finish_candidate_groups(Ok(shared), pr_history_candidates(settings))
}

fn finish_candidate_groups(
    shared: Result<(Vec<Candidate>, Vec<Candidate>), String>,
    history: Vec<Candidate>,
) -> Result<CachedCandidateGroups, String> {
    let (mut pull_requests, work_items) = shared?;
    pull_requests.extend(history);
    Ok(CachedCandidateGroups {
        pull_requests,
        work_items,
    })
}

/// 共有キャッシュ読取の本体。`healthy` は呼び出し元のキャッシュ接続を
/// 使い回してよいかの判定に使う — スキーマ不一致等でクエリ自体が失敗した
/// 場合だけ `false` にし、次回呼び出しで接続を開き直させる。
fn read_candidate_groups(
    connection: &rusqlite::Connection,
    settings: &AzureDevOpsSettings,
) -> ((Vec<Candidate>, Vec<Candidate>), bool) {
    read_candidate_groups_with_identity(connection, settings, read_identity)
}

fn read_candidate_groups_with_identity(
    connection: &rusqlite::Connection,
    settings: &AzureDevOpsSettings,
    identity_for: impl Fn(&str) -> Option<String>,
) -> ((Vec<Candidate>, Vec<Candidate>), bool) {
    let mut pull_requests = Vec::new();
    let mut work_items = Vec::new();
    let mut healthy = true;
    for project in &settings.projects {
        if !valid_project(project) {
            continue;
        }
        let organization = project.organization.trim();
        let project_name = project.project.trim();

        if project.include_pull_requests {
            match shared_cache::read_pull_requests(connection, organization, project_name) {
                Ok(rows) => {
                    let reviewers = match shared_cache::read_reviewers(
                        connection,
                        organization,
                        project_name,
                    ) {
                        Ok(reviewers) => reviewers,
                        Err(_) => {
                            healthy = false;
                            continue;
                        }
                    };
                    let my_id = identity_for(organization);
                    for row in rows {
                        let url = if !row.repository_name.is_empty() {
                            super::convert::pull_request_url(
                                project,
                                &row.repository_name,
                                row.pull_request_id,
                            )
                        } else if let Some(url) = row.web_url {
                            url
                        } else {
                            continue;
                        };
                        let is_active = row.status.eq_ignore_ascii_case("active");
                        let is_mine = my_id.as_deref().is_some_and(|my_id| {
                            row.created_by_id
                                .as_deref()
                                .is_some_and(|id| id.eq_ignore_ascii_case(my_id))
                                || reviewers.iter().any(|reviewer| {
                                    reviewer
                                        .repository_id
                                        .eq_ignore_ascii_case(&row.repository_id)
                                        && reviewer.pull_request_id == row.pull_request_id
                                        && reviewer.reviewer_id.eq_ignore_ascii_case(my_id)
                                })
                        });
                        // 自分の ID が未解決 (初回同期前・connectionData 失敗) の
                        // ときは「誰の PR でもない」側へ倒す。`Option` 同士を
                        // 直接比べると、作成者 ID を持たない行と None が一致して
                        // 他人の PR まで `author` 扱いになる。
                        let is_author = my_id.as_deref().is_some_and(|my_id| {
                            row.created_by_id
                                .as_deref()
                                .is_some_and(|id| id.eq_ignore_ascii_case(my_id))
                        });
                        let my_reviewer = my_id.as_deref().and_then(|my_id| {
                            reviewers.iter().find(|reviewer| {
                                reviewer
                                    .repository_id
                                    .eq_ignore_ascii_case(&row.repository_id)
                                    && reviewer.pull_request_id == row.pull_request_id
                                    && reviewer.reviewer_id.eq_ignore_ascii_case(my_id)
                            })
                        });
                        let is_reviewer = my_reviewer.is_some();
                        let needs_my_review = is_reviewer
                            && is_active
                            && !row.is_draft
                            && my_reviewer.is_some_and(|reviewer| reviewer.vote == 0);
                        let waiting_for_others = is_author
                            && is_active
                            && !row.is_draft
                            && reviewers.iter().any(|reviewer| {
                                reviewer
                                    .repository_id
                                    .eq_ignore_ascii_case(&row.repository_id)
                                    && reviewer.pull_request_id == row.pull_request_id
                                    && reviewer.is_required
                                    && reviewer.vote <= 0
                            });
                        let required: Vec<_> = reviewers
                            .iter()
                            .filter(|reviewer| {
                                reviewer
                                    .repository_id
                                    .eq_ignore_ascii_case(&row.repository_id)
                                    && reviewer.pull_request_id == row.pull_request_id
                                    && reviewer.is_required
                            })
                            .collect();
                        let ready_to_complete = is_author
                            && is_active
                            && !row.is_draft
                            && !required.is_empty()
                            && required.iter().all(|reviewer| reviewer.vote > 0);
                        let is_stale = is_active
                            && parse_rfc3339_unix(&row.creation_date).is_some_and(|created| {
                                unix_timestamp().saturating_sub(created) >= 14 * 24 * 60 * 60
                            });
                        let source_branch = row.source_ref_name.trim_start_matches("refs/heads/");
                        let target_branch = row.target_ref_name.trim_start_matches("refs/heads/");
                        pull_requests.push(Candidate {
                            work_item_type: None,
                            kind: Kind::PullRequest,
                            name: format!("PR {}: {}", row.pull_request_id, row.title),
                            detail: match &row.created_by {
                                Some(author) if !author.is_empty() => format!(
                                    "Azure DevOps — {organization}/{project_name}/{repository} — {} — {source_branch} → {target_branch} — by {author}",
                                    row.status,
                                    repository = row.repository_name,
                                ),
                                _ => format!(
                                    "Azure DevOps — {organization}/{project_name}/{repository} — {} — {source_branch} → {target_branch}",
                                    row.status,
                                    repository = row.repository_name,
                                ),
                            },
                            status: row.status,
                            branch: Some(source_branch.to_string()),
                            url,
                            organization: organization.to_string(),
                            project: project_name.to_string(),
                            aliases: project.aliases.clone(),
                            priority: project.priority,
                            is_mine,
                            is_author,
                            is_reviewer,
                            needs_my_review,
                            waiting_for_others,
                            is_draft: row.is_draft,
                            ready_to_complete,
                            is_stale,
                        });
                    }
                }
                Err(_) => healthy = false,
            }
        }

        if project.include_work_items {
            match shared_cache::read_work_items(connection, organization, project_name) {
                Ok(rows) => {
                    let me = super::assignee::read_unique_name(organization);
                    for row in rows {
                        let url = row.web_url.unwrap_or_else(|| {
                            format!(
                                "{}/_workitems/edit/{}",
                                super::convert::project_url(project),
                                row.id
                            )
                        });
                        let kind = row.work_item_type.as_deref().unwrap_or("Work Item");
                        let state = row.state.as_deref().unwrap_or("");
                        work_items.push(Candidate {
                            work_item_type: Some(kind.to_string()),
                            kind: Kind::WorkItem,
                            status: state.to_string(),
                            name: format!("{}: {}", row.id, row.title),
                            detail: format!(
                                "Azure DevOps — {organization}/{project_name} — {kind} {state}"
                            ),
                            branch: None,
                            url,
                            organization: organization.to_string(),
                            project: project_name.to_string(),
                            aliases: project.aliases.clone(),
                            priority: project.priority,
                            is_mine: super::assignee::is_me(
                                row.assigned_to_unique_name.as_deref(),
                                me.as_deref(),
                            ),
                            is_author: false,
                            is_reviewer: false,
                            needs_my_review: false,
                            waiting_for_others: false,
                            is_draft: false,
                            ready_to_complete: false,
                            is_stale: false,
                        });
                    }
                }
                Err(_) => healthy = false,
            }
        }
    }
    ((pull_requests, work_items), healthy)
}

#[cfg(test)]
#[path = "candidate_cache_test.rs"]
mod tests;
