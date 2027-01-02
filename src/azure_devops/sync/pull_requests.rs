//! `az pr` のライブ検索。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::config::AzureDevOpsSettings;
use crate::quick_launch::PullRequestFilter;

use super::super::api::{
    current_user_id, fetch_pull_request_by_id, fetch_pull_requests_live, fetch_repositories,
    http_client,
};
use super::super::auth_cache::OrganizationValues;
use super::super::cache;
use super::super::convert::{encode_segment, pull_request_cached_row_to_candidate, valid_project};
use super::super::credential::load_credential;
use super::super::{Candidate, item_id_query, title_match_quality};
use super::common::{credential_error_message, format_failure, join_worker, lock_recovering};
use super::work_items::WorkItemReply;

/// PR のライブ検索結果。フィールドは `WorkItemReply` と同じ形だが、
/// `pending_work_items` と混ざらないよう独立した `reply_id` 空間を使う。
pub type PullRequestReply = WorkItemReply;

/// プロジェクト × ステータス 1 組の PR ライブ検索の結果。
type PullRequestFetchOutcome<'a> = (
    &'a crate::config::AzureDevOpsProject,
    &'static str,
    Result<(Vec<Candidate>, bool), String>,
);

/// `az pr` 等がキャッシュ検索で 0 件だったとき、ユーザーが明示的に選んで
/// 叫ぶライブ検索。打ち切り期間を広げて対象ステータスを再取得し、
/// ローカルで `mine` / 検索語をフィルタする。監視プロジェクトが複数でも
/// `az wit` のライブ検索と同様に並列で投げる (プロジェクト × ステータスの
/// 組ごとに 1 リクエスト、`PullRequestStatus::All` なら completed と
/// abandoned の両方を同時に叩く)。
pub fn search_pull_requests_live_async(
    settings: AzureDevOpsSettings,
    statuses: &'static [&'static str],
    filter: PullRequestFilter,
    query: String,
    request_id: u32,
    notify: HWND,
    message: u32,
) {
    let notify = notify.0 as isize;
    let (scope, term) = crate::quick_launch::split_repository_query(&query);
    let scope = scope.map(str::to_string);
    let query = term.to_string();
    // 番号指定 (`az pr 68` / `az 68`) は一覧をスキャンせず PR 単体の API を
    // 直接叩く。一覧の打ち切りより古い PR も拾え、リクエストもプロジェクト
    // ごとに 1 本で済む。番号は状態より強い指定なので状態ごとには分けない
    let item_id = item_id_query(&query).map(str::to_string);
    let statuses: &'static [&'static str] = if item_id.is_some() {
        &["by id"]
    } else {
        statuses
    };
    thread::spawn(move || {
        let mut results = Vec::new();
        let mut failures = Vec::new();
        let mut missing_identity_orgs = Vec::new();
        match http_client() {
            Ok(client) => {
                let targets: Vec<_> = settings
                    .projects
                    .iter()
                    .filter(|project| {
                        valid_project(project)
                            && project.include_pull_requests
                            && scope.as_deref().is_none_or(|scope| {
                                crate::quick_launch::repository_matches_project(scope, project)
                            })
                    })
                    .collect();
                let auth = OrganizationValues::new(
                    targets.iter().map(|project| project.organization.as_str()),
                );
                let jobs: Vec<(&crate::config::AzureDevOpsProject, &'static str)> = targets
                    .iter()
                    .flat_map(|project| statuses.iter().map(move |status| (*project, *status)))
                    .collect();
                let scope_name = scope.as_deref().and_then(|s| s.split('/').nth(2));
                let outcomes: Vec<PullRequestFetchOutcome> = thread::scope(|worker_scope| {
                    let handles: Vec<_> = jobs
                        .iter()
                        .map(|&(project, status)| {
                            let client = &client;
                            let auth = &auth;
                            let item_id = item_id.as_deref();
                            let repo_scope = scope_name;
                            worker_scope.spawn(move || {
                                let outcome = match auth.get_or_init(&project.organization, || {
                                    load_credential(&project.organization).map(|pat| {
                                        // 一時的な通信エラー時は保存済みの ID へ戻す (#351)
                                        let user =
                                            current_user_id(client, &project.organization, &pat)
                                                .ok()
                                                .or_else(|| {
                                                    cache::read_identity(&project.organization)
                                                });
                                        (pat, user)
                                    })
                                }) {
                                    Some(Ok((pat, user))) => {
                                        let identity_known = user.is_some();
                                        match item_id {
                                            Some(id) => fetch_pull_request_by_id(
                                                client,
                                                project,
                                                pat,
                                                user.as_deref(),
                                                id,
                                            )
                                            .map(|row| row.into_iter().collect::<Vec<_>>()),
                                            None => {
                                                let repository_id = resolve_scoped_repository_id(
                                                    client, project, pat, repo_scope,
                                                );
                                                if let ScopedRepository::Missing = repository_id {
                                                    Ok(Vec::new())
                                                } else {
                                                    fetch_pull_requests_live(
                                                        client,
                                                        project,
                                                        pat,
                                                        user.as_deref(),
                                                        status,
                                                        repository_id.as_deref(),
                                                    )
                                                }
                                            }
                                        }
                                        .map(|rows| {
                                            let candidates = rows
                                                .iter()
                                                .map(|row| {
                                                    pull_request_cached_row_to_candidate(
                                                        project, row,
                                                    )
                                                })
                                                .collect();
                                            (candidates, identity_known)
                                        })
                                    }
                                    cached => {
                                        Err(credential_error_message(&project.organization, cached))
                                    }
                                };
                                (project, status, outcome)
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .zip(jobs)
                        .map(|(handle, (project, status))| {
                            join_worker(handle)
                                .unwrap_or_else(|error| (project, status, Err(error)))
                        })
                        .collect()
                });
                for (project, status, outcome) in outcomes {
                    match outcome {
                        Ok((found, identity_known)) => {
                            if !identity_known {
                                missing_identity_orgs.push(project.organization.clone());
                            }
                            results.extend(found);
                        }
                        Err(error) => {
                            crate::panic_log::record(&format!(
                                "azure devops: live pull request search {}/{} ({status}) failed: {error}",
                                project.organization, project.project
                            ));
                            failures.push(format_failure(project, &error));
                        }
                    }
                }
            }
            Err(error) => {
                crate::panic_log::record(&format!(
                    "azure devops: could not initialize pull request client: {error}"
                ));
                failures.push("HTTP client".to_string());
            }
        }
        if let Some(scope) = &scope {
            results.retain(|candidate| {
                crate::quick_launch::repository_matches_url(scope, &candidate.url)
            });
        }
        if !query.trim().is_empty() {
            results.retain(|candidate| title_match_quality(&candidate.name, &query).is_some());
        }
        if filter.mine {
            results.retain(|candidate| candidate.is_mine);
        }
        if filter.author {
            results.retain(|candidate| candidate.is_author);
        }
        if filter.reviewer {
            results.retain(|candidate| candidate.is_reviewer);
        }
        // 残りの絞り込みもキャッシュ検索 (`Index::search`) と同じ条件で
        // 適用する。ここを落とすと `az pr active needs-review` の
        // `Ctrl+Enter` が Active PR を丸ごと返してしまう。
        if filter.needs_review {
            results.retain(|candidate| candidate.needs_my_review);
        }
        if filter.waiting {
            results.retain(|candidate| candidate.waiting_for_others);
        }
        if filter.draft {
            results.retain(|candidate| candidate.is_draft);
        }
        if filter.ready {
            results.retain(|candidate| candidate.ready_to_complete);
        }
        if filter.stale {
            results.retain(|candidate| candidate.is_stale);
        }
        results.sort_by_key(|candidate| {
            (
                title_match_quality(&candidate.name, &query).unwrap_or(u8::MAX),
                candidate.priority,
                candidate.name.to_lowercase(),
            )
        });
        failures.sort();
        failures.dedup();
        let no_results = item_id.as_ref().map_or_else(
            || "No matching pull requests in fetched range.".to_string(),
            |id| format!("PR {id} was not found in the watched projects."),
        );
        let range = if item_id.is_some() {
            "Live PR: by number (status ignored).".to_string()
        } else {
            // 状態を省いた Live 検索は active だけを引く (`for_live`)。キャッシュ側の
            // 既定 (all) と違うので、広げ方を併記して完了済みが消えた理由を示す
            let widen = if filter.status_explicit {
                ""
            } else {
                " Add `all` to include completed and abandoned."
            };
            format!(
                "Live PR: {}, titles only; history up to 1 year / 2,000 per state.{widen}",
                statuses.join("/")
            )
        };
        let mut message_text =
            super::live_message::live_message(results.is_empty(), &failures, &no_results, &range);
        if let Some(notice) = missing_identity_notice(filter, &missing_identity_orgs) {
            message_text = format!("{message_text} — {notice}");
        }
        let empty_message = Some(message_text);
        let mut pending = lock_recovering(pending_pull_requests());
        pending.insert(
            request_id,
            PullRequestReply {
                candidates: results,
                message: empty_message,
            },
        );
        pending.retain(|id, _| *id >= request_id.saturating_sub(3));
        drop(pending);
        unsafe {
            let _ = PostMessageW(
                Some(HWND(notify as *mut _)),
                message,
                WPARAM(request_id as usize),
                LPARAM(0),
            );
        }
    });
}

pub fn take_pull_request_results(request_id: u32) -> Option<PullRequestReply> {
    lock_recovering(pending_pull_requests()).remove(&request_id)
}

fn pending_pull_requests() -> &'static Mutex<HashMap<u32, PullRequestReply>> {
    static PENDING: OnceLock<Mutex<HashMap<u32, PullRequestReply>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

enum ScopedRepository {
    Unscoped,
    Matched(String),
    Missing,
}

impl ScopedRepository {
    fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Matched(id) => Some(id.as_str()),
            Self::Unscoped | Self::Missing => None,
        }
    }
}

/// `repo:<org>/<project>/<repo>` が指定されているとき、リポジトリ GUID を引いて
/// API 側で絞り込む。一覧取得に失敗した場合は `Unscoped` に倒して後段の URL
/// フィルタに任せる。
fn resolve_scoped_repository_id(
    client: &reqwest::blocking::Client,
    project: &crate::config::AzureDevOpsProject,
    pat: &str,
    encoded_repo: Option<&str>,
) -> ScopedRepository {
    let Some(encoded_repo) = encoded_repo else {
        return ScopedRepository::Unscoped;
    };
    match fetch_repositories(client, project, pat) {
        Ok(repositories) => repositories
            .into_iter()
            .find(|(name, _)| encode_segment(name).eq_ignore_ascii_case(encoded_repo))
            .map_or(ScopedRepository::Missing, |(_, id)| {
                ScopedRepository::Matched(id)
            }),
        Err(error) => {
            crate::panic_log::record(&format!(
                "azure devops: could not resolve repository scope {encoded_repo} in {}/{}: {error}",
                project.organization, project.project
            ));
            ScopedRepository::Unscoped
        }
    }
}

fn has_personal_filter(filter: PullRequestFilter) -> bool {
    filter.mine
        || filter.author
        || filter.reviewer
        || filter.needs_review
        || filter.waiting
        || filter.ready
}

fn missing_identity_notice(filter: PullRequestFilter, orgs: &[String]) -> Option<String> {
    if !has_personal_filter(filter) || orgs.is_empty() {
        return None;
    }
    let mut unique = orgs.to_vec();
    unique.sort();
    unique.dedup();
    Some(format!(
        "Personal filters could not be evaluated (user identity unavailable for {}).",
        unique.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_identity_notice_is_added_only_for_personal_filters() {
        let orgs = vec!["org-b".into(), "org-a".into(), "org-a".into()];
        assert_eq!(
            missing_identity_notice(PullRequestFilter::default(), &orgs),
            None
        );

        let draft_only = PullRequestFilter {
            draft: true,
            ..PullRequestFilter::default()
        };
        assert_eq!(missing_identity_notice(draft_only, &orgs), None);

        for filter in [
            PullRequestFilter {
                mine: true,
                ..PullRequestFilter::default()
            },
            PullRequestFilter {
                author: true,
                ..PullRequestFilter::default()
            },
            PullRequestFilter {
                reviewer: true,
                ..PullRequestFilter::default()
            },
            PullRequestFilter {
                needs_review: true,
                ..PullRequestFilter::default()
            },
            PullRequestFilter {
                waiting: true,
                ..PullRequestFilter::default()
            },
            PullRequestFilter {
                ready: true,
                ..PullRequestFilter::default()
            },
        ] {
            let notice = missing_identity_notice(filter, &orgs).expect("notice");
            assert!(notice.contains("Personal filters could not be evaluated"));
            assert!(notice.contains("org-a, org-b"));
        }
    }
}
