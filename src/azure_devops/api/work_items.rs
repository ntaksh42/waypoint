//! Work Item の取得・WIQL クエリ・共有キャッシュ同期。

use serde_json::json;

use crate::config::AzureDevOpsProject;

use super::super::convert::{
    encode_segment, json_i64, project_url, work_item_batch_candidates, work_item_candidates,
};
use super::super::shared_cache::{self, SharedWorkItem};
use super::super::{Candidate, exact_id_query};
use super::http::{API_VERSION, get_json, post_json};
use super::pull_requests::SHARED_CACHE_FRESHNESS;

/// `az wit <query>` のライブ全文検索 (ユーザーがキャッシュ検索で見つからず
/// 明示的に追加取得を選んだときだけ呼ぶ) 1 回あたりの上限。
const WORK_ITEM_RESULT_LIMIT: usize = 300;
/// `fetch_work_items` が空クエリで呼ばれた場合に返す「最近更新された
/// Work Item」の上限 (プロジェクトごと)。通常の Quick Launch 表示は
/// 共有キャッシュ (`shared_cache`) を見るのでここへは来ない。
const RECENT_WORK_ITEM_LIMIT: usize = 800;

/// `az optimize` 用に集計する「最近の作業」の期間。
pub(crate) const RECENT_ACTIVITY_WINDOW_DAYS: i64 = 90;
const WORK_ITEM_BATCH_LIMIT: usize = 200;

/// 直近の自分の作業に含まれる Area / Iteration Path。
pub(crate) struct RecentActivityPaths {
    /// 読み取れた Work Item の件数。Area / Iteration Path は未設定の
    /// Work Item では欠けるため、`areas.len()` / `iterations.len()` を
    /// 作業量として使うと、Iteration を運用していないプロジェクトが
    /// 「活動ゼロ」に見えてしまう。
    pub items: usize,
    pub areas: Vec<String>,
    pub iterations: Vec<String>,
}

pub(crate) fn sync_work_items_to_shared_cache(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    current_user: Option<&str>,
    force: bool,
) -> Result<(), String> {
    let organization = project.organization.trim().to_string();
    let project_name = project.project.trim().to_string();
    if shared_cache::can_skip_fetch(
        &organization,
        &project_name,
        shared_cache::KIND_WORK_ITEMS,
        SHARED_CACHE_FRESHNESS,
        force,
    ) {
        return Ok(());
    }

    let rows = fetch_work_items_for_shared_cache(client, project, pat, current_user)?;
    let mut conn = shared_cache::open()?;
    shared_cache::write_work_items(&mut conn, &organization, &project_name, &rows)?;
    shared_cache::mark_synced(
        &conn,
        &organization,
        &project_name,
        shared_cache::KIND_WORK_ITEMS,
        shared_cache::SYNCED_BY,
    )
}

/// 共有キャッシュ向けの Work Item 取得。`fetch_recent_work_items`
/// (waypoint 自身のライブ検索用、`Candidate` を返す) とは別に、共有先の
/// 他アプリ (DevDeck) が使う `assigned_to` / `tags` などの生フィールドも
/// 合わせて取得する。
fn fetch_work_items_for_shared_cache(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    current_user: Option<&str>,
) -> Result<Vec<SharedWorkItem>, String> {
    let base = format!(
        "https://dev.azure.com/{}/{}",
        encode_segment(&project.organization),
        encode_segment(&project.project)
    );
    let ids = fetch_recent_work_item_ids(client, &base, project, pat, RECENT_WORK_ITEM_LIMIT)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let values = fetch_work_item_fields(
        client,
        &base,
        pat,
        &ids,
        &[
            "System.Id",
            "System.Title",
            "System.State",
            "System.WorkItemType",
            "System.AssignedTo",
            "System.ChangedDate",
            "System.Tags",
        ],
    )?;
    super::super::assignee::learn_unique_name(&project.organization, current_user, &values);
    Ok(values
        .iter()
        .filter_map(|item| {
            let fields = &item["fields"];
            let id = json_i64(&fields["System.Id"]).or_else(|| json_i64(&item["id"]))?;
            let title = fields["System.Title"].as_str()?.to_string();
            Some(SharedWorkItem {
                id,
                title,
                work_item_type: fields["System.WorkItemType"].as_str().map(str::to_string),
                state: fields["System.State"].as_str().map(str::to_string),
                assigned_to: fields["System.AssignedTo"]["displayName"]
                    .as_str()
                    .map(str::to_string),
                assigned_to_unique_name: fields["System.AssignedTo"]["uniqueName"]
                    .as_str()
                    .map(str::to_string),
                changed_date: fields["System.ChangedDate"].as_str().map(str::to_string),
                web_url: Some(format!("{}/_workitems/edit/{id}", project_url(project))),
                tags: fields["System.Tags"].as_str().map(str::to_string),
            })
        })
        .collect())
}

/// `workitemsbatch` へ ID をまとめて投げる。Azure DevOps はこの API を
/// **1 リクエスト 200 件まで**に制限するため、それを超えると HTTP 400 で
/// 取得全体が失敗する (`$top` は 200 より大きいので実際に踏む)。呼び出し側が
/// 上限を意識しなくて済むよう、ここで分割して結果を連結する。
fn fetch_work_item_fields(
    client: &reqwest::blocking::Client,
    base: &str,
    pat: &str,
    ids: &[i64],
    fields: &[&str],
) -> Result<Vec<serde_json::Value>, String> {
    let mut values = Vec::new();
    for chunk in ids.chunks(WORK_ITEM_BATCH_LIMIT) {
        let items = post_json(
            client,
            &format!("{base}/_apis/wit/workitemsbatch?api-version={API_VERSION}"),
            pat,
            &json!({ "ids": chunk, "fields": fields, "errorPolicy": "omit" }),
        )?;
        values.extend(items["value"].as_array().into_iter().flatten().cloned());
    }
    Ok(values)
}

pub(crate) fn fetch_work_items(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    query: &str,
) -> Result<Vec<Candidate>, String> {
    if query.trim().is_empty() {
        return fetch_recent_work_items(client, project, pat);
    }
    // `#<番号>` は全文検索 (番号を本文に含む項目まで拾う) ではなく ID で直接引く。
    if let Some(id) = exact_id_query(query) {
        return fetch_work_items_by_wiql(
            client,
            project,
            pat,
            &work_item_id_wiql(project, id),
            None,
        );
    }
    let url = format!(
        "https://almsearch.dev.azure.com/{}/{}/_apis/search/workitemsearchresults?api-version={API_VERSION}",
        encode_segment(&project.organization),
        encode_segment(&project.project)
    );
    // ユーザーが明示的に選ぶライブ検索なので、`interest_areas` では絞らず
    // プロジェクト全体を対象にする (`fetch_pull_requests_live` が
    // `interest_repositories` を無視するのと同じ理由)。
    let body = json!({ "searchText": query, "$skip": 0, "$top": WORK_ITEM_RESULT_LIMIT, "includeFacets": false });
    let value = post_json(client, &url, pat, &body)?;
    let me = super::super::assignee::read_unique_name(&project.organization);
    Ok(work_item_candidates(project, &value, me.as_deref()))
}

const CLOSED_WORK_ITEM_STATES: &str = "'Closed', 'Done', 'Removed'";

/// Area / Iteration の関心パスが設定されていれば `UNDER` 条件で WIQL を絞り込む。
/// 同じ種類のパスは OR、Area と Iteration の間は AND で結ぶ。どちらも空なら
/// プロジェクト全体を対象にする。WIQL は URL にプロジェクトを入れても組織全体を
/// 検索するので、`[System.TeamProject]` の条件は常に付ける。
fn work_item_scope_clauses(project: &AzureDevOpsProject) -> Vec<String> {
    let mut clauses = vec![team_project_clause(&project.project)];
    if !project.interest_areas.is_empty() {
        let areas = project
            .interest_areas
            .iter()
            .map(|area| format!("[System.AreaPath] UNDER '{}'", wiql_escape(area)))
            .collect::<Vec<_>>()
            .join(" OR ");
        clauses.push(format!("({areas})"));
    }
    if !project.interest_iterations.is_empty() {
        let iterations = project
            .interest_iterations
            .iter()
            .map(|iteration| format!("[System.IterationPath] UNDER '{}'", wiql_escape(iteration)))
            .collect::<Vec<_>>()
            .join(" OR ");
        clauses.push(format!("({iterations})"));
    }
    clauses
}

/// Active 等、未完了の Work Item を取得する WIQL。
/// 完了済み項目で `$top=800` の枠を食い潰して Active 項目が落ちるのを防ぐ。
fn open_work_items_wiql(project: &AzureDevOpsProject) -> String {
    let mut clauses = work_item_scope_clauses(project);
    clauses.push(format!("[System.State] NOT IN ({CLOSED_WORK_ITEM_STATES})"));
    format!(
        "SELECT [System.Id] FROM WorkItems WHERE {} ORDER BY [System.ChangedDate] DESC",
        clauses.join(" AND ")
    )
}

/// Closed / Done / Removed の Work Item を残り枠だけ補完取得する WIQL。
fn closed_work_items_wiql(project: &AzureDevOpsProject) -> String {
    let mut clauses = work_item_scope_clauses(project);
    clauses.push(format!("[System.State] IN ({CLOSED_WORK_ITEM_STATES})"));
    format!(
        "SELECT [System.Id] FROM WorkItems WHERE {} ORDER BY [System.ChangedDate] DESC",
        clauses.join(" AND ")
    )
}

/// 未完了を優先して上限まで ID を集め、枠が残った場合だけ完了済みで補う。
fn fetch_recent_work_item_ids(
    client: &reqwest::blocking::Client,
    base: &str,
    project: &AzureDevOpsProject,
    pat: &str,
    limit: usize,
) -> Result<Vec<i64>, String> {
    fetch_recent_work_item_ids_with(project, limit, |wiql, top| {
        let query = post_json(
            client,
            &format!("{base}/_apis/wit/wiql?api-version={API_VERSION}&$top={top}"),
            pat,
            &json!({ "query": wiql }),
        )?;
        Ok(query["workItems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| json_i64(&item["id"]))
            .collect())
    })
}

fn fetch_recent_work_item_ids_with(
    project: &AzureDevOpsProject,
    limit: usize,
    mut query_ids: impl FnMut(&str, usize) -> Result<Vec<i64>, String>,
) -> Result<Vec<i64>, String> {
    let mut ids = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for id in query_ids(&open_work_items_wiql(project), limit)? {
        if seen.insert(id) {
            ids.push(id);
        }
    }
    if ids.len() < limit {
        let remaining = limit - ids.len();
        match query_ids(&closed_work_items_wiql(project), remaining) {
            Ok(closed_ids) => {
                for id in closed_ids {
                    if seen.insert(id) {
                        ids.push(id);
                    }
                }
            }
            Err(error) if !ids.is_empty() => {
                crate::panic_log::record(&format!(
                    "Azure DevOps closed work items WIQL failed for {}/{}: {error}",
                    project.organization, project.project
                ));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(ids)
}

/// ID 完全一致の WIQL。ID は組織内で一意なので、他プロジェクトの項目を
/// このプロジェクトの URL で開かないようプロジェクトで絞る。WIQL REST API は
/// `@project` マクロを展開しない (`fetch_recent_activity_paths` 参照) ため、
/// プロジェクト名はリテラルで埋め込む。
fn work_item_id_wiql(project: &AzureDevOpsProject, id: &str) -> String {
    format!(
        "SELECT [System.Id] FROM WorkItems WHERE [System.Id] = {id} AND {}",
        team_project_clause(&project.project)
    )
}

pub(super) fn team_project_clause(project: &str) -> String {
    format!("[System.TeamProject] = '{}'", wiql_escape(project))
}

/// WIQL の文字列リテラル内でシングルクォートをエスケープする。
fn wiql_escape(value: &str) -> String {
    value.replace('\'', "''")
}

/// WIQL で ID だけを取得し、詳細は batch API で一度に読む。プロジェクトごとの
/// 往復は WIQL の `$top` を指定するかどうかに関わらず二回で収まる。
fn fetch_work_items_by_wiql(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
    wiql: &str,
    top: Option<usize>,
) -> Result<Vec<Candidate>, String> {
    let base = format!(
        "https://dev.azure.com/{}/{}",
        encode_segment(&project.organization),
        encode_segment(&project.project)
    );
    let top_param = top.map_or(String::new(), |top| format!("&$top={top}"));
    let query = post_json(
        client,
        &format!("{base}/_apis/wit/wiql?api-version={API_VERSION}{top_param}"),
        pat,
        &json!({ "query": wiql }),
    )?;
    let ids: Vec<i64> = query["workItems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| json_i64(&item["id"]))
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    fetch_work_item_candidates_by_ids(client, &base, project, pat, &ids)
}

fn fetch_work_item_candidates_by_ids(
    client: &reqwest::blocking::Client,
    base: &str,
    project: &AzureDevOpsProject,
    pat: &str,
    ids: &[i64],
) -> Result<Vec<Candidate>, String> {
    let values = fetch_work_item_fields(
        client,
        base,
        pat,
        ids,
        &[
            "System.Id",
            "System.Title",
            "System.State",
            "System.WorkItemType",
            "System.AssignedTo",
        ],
    )?;
    let me = super::super::assignee::read_unique_name(&project.organization);
    Ok(work_item_batch_candidates(
        project,
        &json!({ "value": values }),
        me.as_deref(),
    ))
}

/// 空の `az wit` 用に、最近更新された Work Item を未完了優先の WIQL で取得する。
pub(crate) fn fetch_recent_work_items(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
) -> Result<Vec<Candidate>, String> {
    let base = format!(
        "https://dev.azure.com/{}/{}",
        encode_segment(&project.organization),
        encode_segment(&project.project)
    );
    let ids = fetch_recent_work_item_ids(client, &base, project, pat, RECENT_WORK_ITEM_LIMIT)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    fetch_work_item_candidates_by_ids(client, &base, project, pat, &ids)
}

/// Azure DevOps のアカウント単位「最近の作業」API を使う。WIQL REST API では
/// `@Me` / `@Project` などの UI マクロが展開されないため、これらを含む WIQL
/// では HTTP 400 または空結果になる。応答を対象プロジェクトと直近 90 日で
/// 絞り、必要な Work Item だけを batch API で読み直す。
pub(crate) fn fetch_recent_activity_paths(
    client: &reqwest::blocking::Client,
    project: &AzureDevOpsProject,
    pat: &str,
) -> Result<RecentActivityPaths, String> {
    let activity = get_json(
        client,
        &format!(
            "https://dev.azure.com/{}/_apis/work/accountmyworkrecentactivity?api-version={API_VERSION}",
            encode_segment(&project.organization)
        ),
        pat,
    )?;
    let cutoff = recent_activity_cutoff_date();
    let ids = recent_activity_ids(&activity, project.project.trim(), &cutoff);
    if ids.is_empty() {
        return Ok(RecentActivityPaths {
            items: 0,
            areas: Vec::new(),
            iterations: Vec::new(),
        });
    }
    let base = format!(
        "https://dev.azure.com/{}/{}",
        encode_segment(&project.organization),
        encode_segment(&project.project)
    );
    let values = fetch_work_item_fields(
        client,
        &base,
        pat,
        &ids,
        &["System.AreaPath", "System.IterationPath"],
    )?;
    let mut paths = RecentActivityPaths {
        items: values.len(),
        areas: Vec::new(),
        iterations: Vec::new(),
    };
    for item in &values {
        if let Some(path) = item["fields"]["System.AreaPath"].as_str() {
            paths.areas.push(path.to_string());
        }
        if let Some(path) = item["fields"]["System.IterationPath"].as_str() {
            paths.iterations.push(path.to_string());
        }
    }
    Ok(paths)
}

fn recent_activity_ids(activity: &serde_json::Value, project: &str, cutoff: &str) -> Vec<i64> {
    activity
        .as_array()
        .or_else(|| activity["value"].as_array())
        .into_iter()
        .flatten()
        .filter(|item| {
            item["teamProject"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(project))
                && item["activityDate"]
                    .as_str()
                    .and_then(|date| date.get(..10))
                    .is_some_and(|date| date >= cutoff)
        })
        .filter_map(|item| json_i64(&item["id"]))
        .collect()
}

fn recent_activity_cutoff_date() -> String {
    let current_days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86_400;
    date_from_unix_days(current_days.saturating_sub(RECENT_ACTIVITY_WINDOW_DAYS as u64))
}

/// UNIX epoch からの日数を ISO 8601 の日付へ変換する。Azure DevOps の
/// `activityDate` は UTC の ISO 8601 なので、日付部分はこの形式で比較できる。
fn date_from_unix_days(days: u64) -> String {
    let z = days as i64 + 719_468;
    let era = z / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = month_index + if month_index < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
#[path = "work_items_test.rs"]
mod tests;
