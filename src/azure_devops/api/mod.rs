//! Azure DevOps REST API 呼び出し。

mod areas;
mod http;
mod pipelines;
mod pull_request_by_id;
mod pull_requests;
mod work_items;

use crate::config::AzureDevOpsProject;

use super::cache::{read_identity, record_project_success, replace_project_cache, write_identity};
use super::periodic::{self, Target};

pub(crate) use http::{API_VERSION, get_json, get_json_with_continuation, http_client};

pub use areas::{fetch_area_nodes, fetch_my_area_suggestions};
pub use pull_requests::list_repository_names;

pub(crate) use pipelines::fetch_pipelines;
pub(crate) use pull_request_by_id::fetch_pull_request_by_id;
pub(crate) use pull_requests::{fetch_pull_requests_live, fetch_repositories, short_ref};
pub(crate) use work_items::{RecentActivityPaths, fetch_recent_activity_paths, fetch_work_items};

/// Active PR と Work Item は共有キャッシュ (`shared_cache`) にだけ書き、
/// waypoint 自身の DB には複製を持たない。共有キャッシュが新しければ
/// (自分でも DevDeck でも直近更新していれば) API を叩かずスキップする。
/// PR の Completed/Abandoned 履歴は共有キャッシュの対象外 (DevDeck は
/// Active しか同期しない) なので、引き続き waypoint 自身の DB に保存する。
pub(crate) fn refresh_project(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    force: bool,
) -> Result<(), String> {
    // 共有キャッシュを読んでスキップする場合でも is_mine の判定に自分の
    // ID が要る。保存済みがあれば通信せず、強制取得では取り直す
    let current_user = resolve_identity(client, project, pat, force);
    let current_user = current_user.as_deref();
    // 対象ごとに独立して取得する。1 つが失敗しても残りは更新し、失敗した
    // 対象は書き込まないので前回のキャッシュが残る
    let history = (|| {
        if !force && !periodic::is_due(Target::PullRequestHistory, project) {
            return Ok(());
        }
        let rows = if project.include_pull_requests {
            pull_requests::fetch_pull_request_history(client, project, pat, current_user)?
        } else {
            Vec::new()
        };
        replace_project_cache(project, &rows)?;
        periodic::mark_done(Target::PullRequestHistory, project)
    })();
    let active = if project.include_pull_requests {
        pull_requests::sync_active_prs_to_shared_cache(client, project, pat, force)
    } else {
        Ok(())
    };
    let work_items = if project.include_work_items {
        let result =
            work_items::sync_work_items_to_shared_cache(client, project, pat, current_user, force);
        // 色・アイコンは飾りなので、取れなくても同期全体は失敗させない。
        if (force || periodic::is_due(Target::WorkItemTypes, project))
            && let Err(error) = super::work_item_types::sync_work_item_types(client, project, pat)
                .and_then(|()| periodic::mark_done(Target::WorkItemTypes, project))
        {
            crate::panic_log::record(&format!(
                "azure devops: could not fetch work item types for {}/{}: {error}",
                project.organization, project.project
            ));
        }
        result
    } else {
        Ok(())
    };
    combine_failures([
        ("PR history", history),
        ("Active PRs", active),
        ("Work items", work_items),
    ])?;

    record_project_success(project)
}

/// 認証済みユーザーの ID。解決できなければ `None` で同期を続ける。
fn resolve_identity(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    force: bool,
) -> Option<String> {
    if !force && let Some(user_id) = read_identity(&project.organization) {
        return Some(user_id);
    }
    let user_id = match current_user_id(client, &project.organization, pat) {
        Ok(user_id) => user_id,
        Err(error) => {
            crate::panic_log::record(&format!(
                "azure devops: could not resolve identity for {}: {error}",
                project.organization
            ));
            // 取り直しに失敗しても、保存済みがあれば「自分の項目」の判定を保つ
            return read_identity(&project.organization);
        }
    };
    if let Err(error) = write_identity(project.organization.trim(), &user_id) {
        crate::panic_log::record(&format!(
            "azure devops: could not cache identity for {}: {error}",
            project.organization
        ));
    }
    Some(user_id)
}

/// 失敗した対象の名前と理由を 1 つのエラーにまとめる。
fn combine_failures<const N: usize>(
    results: [(&str, Result<(), String>); N],
) -> Result<(), String> {
    let failures: Vec<_> = results
        .into_iter()
        .filter_map(|(target, result)| result.err().map(|error| format!("{target}: {error}")))
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

pub(crate) fn current_user_id(
    client: &reqwest::blocking::Client,
    organization: &str,
    pat: &str,
) -> Result<String, String> {
    let url = format!(
        "https://dev.azure.com/{}/_apis/connectionData?connectOptions=1&api-version=7.1-preview.1",
        super::convert::encode_segment(organization)
    );
    get_json(client, &url, pat)?["authenticatedUser"]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "Azure DevOps did not return the authenticated user.".to_string())
}

#[cfg(test)]
mod tests {
    use super::combine_failures;

    #[test]
    fn combine_failures_names_every_failed_target() {
        assert_eq!(combine_failures([("a", Ok(())), ("b", Ok(()))]), Ok(()));
        assert_eq!(
            combine_failures([
                ("a", Err("x".into())),
                ("b", Ok(())),
                ("c", Err("y".into()))
            ]),
            Err("a: x; c: y".to_string())
        );
    }
}
