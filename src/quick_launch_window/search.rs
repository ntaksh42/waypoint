//! 検索実行・非同期結果の反映。

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::azure_live::{
    invalidate_azure_live_searches, live_pipeline_search_entry, live_pull_request_search_entry,
    missing_azure_item_id, missing_azure_pull_request_id, missing_azure_work_item_id,
    show_azure_suggest_entry, start_azure_work_item_query, work_item_lookup_entry,
};
pub(super) use super::list::{build_rows, populate_empty_message, populate_list};
use super::{
    EDIT_HEIGHT, EVERYTHING_MAX_RESULTS, EVERYTHING_REPLY_ID_START, MAX_LIST_RESULTS, PADDING,
    STATE, State,
};
use crate::config::OpenMode;
use crate::quick_launch::{AzureCommand, azure_command};

/// 検索結果を作り直し、リストボックスへ反映する。
///
/// `SendMessageW` は同期呼び出しで、リストボックスは所有者へ
/// `WM_ERASEBKGND` / `WM_DRAWITEM` をその場で送り返す。再入した
/// `window_proc` は STATE を `borrow()` するため、**借用を保持したまま
/// Win32 を呼んではいけない** (保持すると BorrowMutError で panic し、
/// `window_proc` は unwind 不可なので abort する)。
/// 借用中は検索と `results` の更新だけを行い、描画用の値を取り出してから
/// 借用を解放し、その後で `SendMessageW` を呼ぶ。
/// 検索窓に出すモードバッジを入力文字列から判定し、変わっていれば
/// 検索窓部分だけ再描画する。
pub(super) fn update_badge(state: &RefCell<State>, query: &str) {
    let badge = crate::quick_launch::prefix_badge(query);
    let live_hint = crate::quick_launch::azure_live_request(query).is_some();
    let (window, dpi, changed) = {
        let mut state = state.borrow_mut();
        let changed = state.badge != badge || state.live_search_hint != live_hint;
        state.badge = badge;
        state.live_search_hint = live_hint;
        (state.window, state.dpi, changed)
    };
    if changed {
        invalidate_search_bar(window, dpi);
    }
}

/// 検索窓 (バッジを含む上部の帯) だけを再描画対象にする。
/// リスト部分を巻き込まないことで、バッジ更新のたびにリスト全体が
/// ちらつくのを防ぐ。
pub(super) fn invalidate_search_bar(window: Option<HWND>, dpi: u32) {
    let Some(window) = window else {
        return;
    };
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(window, &mut client);
        let search_rect = RECT {
            left: 0,
            top: 0,
            right: client.right,
            bottom: super::layout::scale(PADDING, dpi) * 2 + super::layout::scale(EDIT_HEIGHT, dpi),
        };
        let _ = InvalidateRect(Some(window), Some(&search_rect), false);
    }
}

pub(super) fn update_results(state: &RefCell<State>) {
    // read_text も Win32 呼び出しなので借用の外で済ませる
    let edit = state.borrow().edit;
    let query = edit.map(super::input::read_text).unwrap_or_default();
    if super::action_menu::render(state) || super::alias_edit::render(state) {
        return;
    }
    super::alias_edit::watch_live_results(state, &query);
    // 入力が変わった時点で、先行する Live 検索の応答は現在の候補ではない。
    // リクエスト自体は中断できないため、到着時に捨てる。
    invalidate_azure_live_searches(&mut state.borrow_mut());
    update_badge(state, &query);
    super::path_browse::sync(state, &query);
    super::configure::request_tabs_if_empty(state, &query);

    if let Some(rest) = query.strip_prefix(crate::quick_launch::EVERYTHING_PREFIX) {
        start_everything_query(state, rest);
        return;
    }
    if let Some(rest) = query.strip_prefix(crate::quick_launch::ALIAS_LIST_PREFIX) {
        super::snapshot::show_alias_results(state, rest);
        return;
    }
    if let Some(rest) = query.strip_prefix(crate::quick_launch::KILL_PROCESS_PREFIX) {
        super::snapshot::show_process_results(state, rest);
        return;
    }
    if let Some(rest) = query.strip_prefix(crate::quick_launch::WORKSPACE_PREFIX) {
        super::snapshot::show_workspace_results(state, rest);
        return;
    }
    if let Some(rest) = query.strip_prefix(crate::quick_launch::AGENT_SESSIONS_PREFIX) {
        super::snapshot::show_session_results(state, rest);
        return;
    }
    if let Some((crate::quick_launch::AzureCommand::WorkItems(filter), rest)) =
        crate::quick_launch::azure_command(&query)
    {
        start_azure_work_item_query(state, &query, filter, rest);
        return;
    }
    if let Some((crate::quick_launch::AzureCommand::Suggest, _)) =
        crate::quick_launch::azure_command(&query)
    {
        show_azure_suggest_entry(state);
        return;
    }
    let mut path_select = None;
    let is_path = crate::quick_launch::normalize_path_input(&query).is_some();
    let calculation = crate::quick_launch::calc_entry(&query);
    let is_calculation = calculation.is_some();
    let (list, labels, rows, copy_feedback_cleared, relayout, window, dpi) = {
        let mut state = state.borrow_mut();
        let relayout = super::dispatch::set_everything_active(&mut state, false);
        state.empty_message = None;
        // COPIED バッジは update_badge のプレフィックスバッジ変化検知の
        // 対象外なので、ここで変化を見て自前で再描画要求しないと、次に
        // 何か別の理由で再描画されるまで古い COPIED 表示が残り続ける。
        let copy_feedback_cleared = state.copy_feedback;
        state.copy_feedback = false;
        state.highlight_term = if query.is_empty() {
            String::new()
        } else {
            crate::quick_launch::effective_search_term(&query).to_string()
        };
        let sections = if query.is_empty() {
            Some(state.index.sections())
        } else if query == crate::quick_launch::AZURE_DEVOPS_PREFIX {
            // `az ` 直後: 最近開いた Azure 項目があれば Recent 区分を先頭に出す (FR-9.18.7)
            state.index.azure_sections()
        } else {
            None
        };
        let section_headers = if let Some(sections) = sections {
            // 絞り込みなし: Spotlight 風に区分見出し付きで一覧を組み立てる
            let mut results = Vec::new();
            let mut section_headers = Vec::new();
            for (label, entries) in sections {
                section_headers.push((results.len(), label));
                results.extend(entries.into_iter().cloned());
            }
            state.results = results;
            section_headers
        } else {
            // `state.results` が前回の表示上限 (MAX_LIST_RESULTS) で切り詰め
            // 済みだと、絞り込みで再び上位に来るはずの候補 (切り詰めで
            // 落ちた 25 件目以降) が母集団に無く拾えない。切り詰めが
            // 起きていた回だけは安全側に倒し、全候補への再検索にフォールバック
            // する (実測: 候補 25 件超のとき、絞り込みを続けると本来ヒット
            // するはずの候補が一覧から消えていた)。
            state.results = if !query.starts_with(crate::quick_launch::CLAUDE_CODE_PREFIX)
                && state.index.aliases.live.is_empty()
                && let Some(search_term) = refinable_search_term(
                    state.previous_query.as_deref(),
                    &query,
                    state.results.len(),
                )
                && let Some(refined) = crate::quick_launch::try_refine_entries(
                    &state.results,
                    search_term,
                    state.index.search_paths_for(&query),
                    &state.index.ranking.for_query(&query),
                    if crate::quick_launch::prefix_badge(&query).is_none() {
                        state.index.search_order
                    } else {
                        crate::quick_launch::SearchOrder::BestMatchFirst
                    },
                ) {
                refined
                    .into_iter()
                    .take(MAX_LIST_RESULTS)
                    .cloned()
                    .collect()
            } else {
                state
                    .index
                    .search(&query)
                    .into_iter()
                    .take(MAX_LIST_RESULTS)
                    .cloned()
                    .collect()
            };
            // 別名 (FR-9.30) の一致を先頭・前方一致の段へ差し込む
            let results = std::mem::take(&mut state.results);
            state.results = state.index.apply_aliases(&query, results, MAX_LIST_RESULTS);
            // PR 検索がキャッシュで 0 件だったとき、末尾に明示的なライブ
            // 検索の入口を足す。API 全文検索が無いため、打ち切り期間を
            // 一時的に広げて再取得する以外に取りこぼしを拾う手段が無い。
            //
            // PR 番号 (数字だけ) を指定した場合は 0 件でなくても足す。番号が
            // 部分一致する別の PR が 1 件でも居ると `is_empty()` が false に
            // なり、目的の PR がキャッシュに無いときにライブ検索へ辿り着く
            // 手段が消えてしまうため (実測でこれを踏んだ)。
            //
            // サブコマンド無しの `az <番号>` でも、その番号の PR が一覧に無ければ
            // 同じ入口を足す (選ぶと PR 単体の API を直接叩く)。
            let live_pull_request = match crate::quick_launch::azure_command(&query) {
                Some((crate::quick_launch::AzureCommand::PullRequests(filter), rest))
                    if state.results.is_empty() || missing_azure_item_id(&state.results, rest) =>
                {
                    Some((filter, rest))
                }
                Some((crate::quick_launch::AzureCommand::All, rest))
                    if missing_azure_pull_request_id(&state.results, rest) =>
                {
                    Some((Default::default(), rest))
                }
                _ => None,
            };
            if let Some((filter, rest)) = live_pull_request {
                state
                    .results
                    .push(live_pull_request_search_entry(filter, rest));
            }
            // `az <番号>` は Work Item の番号でもあり得る。その番号の Work Item が
            // 一覧に無ければ、ID で直接引く入口も並べる
            if let Some((crate::quick_launch::AzureCommand::All, rest)) =
                crate::quick_launch::azure_command(&query)
                && missing_azure_work_item_id(&state.results, rest)
            {
                state.results.push(work_item_lookup_entry(rest));
            }
            // Pipeline は永続キャッシュを持たないので、`Index::search` は
            // 常に 0 件を返す (`quick_launch/search.rs` 参照)。ここで毎回
            // ライブ検索への入口を足す — PR/Work Item と違い「キャッシュに
            // 無かった」ではなく最初から Live 検索専用のため無条件。
            if state.results.is_empty()
                && let Some((crate::quick_launch::AzureCommand::Pipelines(filter), rest)) =
                    crate::quick_launch::azure_command(&query)
            {
                state.results.push(live_pipeline_search_entry(filter, rest));
            }
            // 途中まで打った属性の補完を先頭に置く (FR-9.18 属性)。
            // ライブ検索の入口は「キャッシュで 0 件か」で決めるので、その判定の後で足す
            let attributes = crate::quick_launch::azure_attribute_completions(&query);
            state.results.splice(0..0, attributes);
            // `??` は索引を持たないため、`Index::search` は常に 0 件を返す。
            // 入力から確定候補 1 件をここで組み立てる (FR-9.21)。
            if let Some(engine) = state.index.web_search
                && let Some(rest) = query.strip_prefix(crate::quick_launch::WEB_SEARCH_PREFIX)
            {
                state
                    .results
                    .push(crate::quick_launch::web_search_entry(engine, rest));
            }
            if let Some(entry) = state.index.claude_code_entry(&query) {
                state.results.push(entry);
            }
            // パス直接入力 (FR-9.24)。閲覧中は列挙したサブフォルダに置き換わる (FR-9.25)
            if let Some(entry) = crate::quick_launch::path_entry(&query) {
                path_select = super::path_browse::apply_results(&mut state, entry);
            }
            // 計算結果は 1 行目に出し、他の候補は 2 行目以降に残す (FR-9.32)
            if let Some(entry) = calculation {
                state.results.insert(0, entry);
                state.results.truncate(MAX_LIST_RESULTS);
            }
            Vec::new()
        };
        if state.results.is_empty() && matches!(azure_command(&query), Some((AzureCommand::New, _)))
        {
            state.empty_message =
                Some("No matching creation command. Try az new bug, task, story, or pr.".into());
        }
        if state.empty_message.is_none() {
            state.empty_message = azure_notice(&query, azure_cache_notice(&query));
        }
        // 入力の一致で出た候補ではないため、絞り込みの母集団にしない
        let tab_setup = state
            .results
            .first()
            .is_some_and(|entry| entry.action == crate::quick_launch::Action::OpenTabSetupGuide);
        state.previous_query = (!is_path && !is_calculation && !tab_setup).then(|| query.clone());
        let (labels, rows) = build_rows(&state.results, &section_headers);
        let (labels, rows) =
            super::list::with_message(labels, rows, state.empty_message.as_deref());
        state.rows = rows.clone();
        (
            state.list,
            labels,
            rows,
            copy_feedback_cleared,
            relayout,
            state.window,
            state.dpi,
        )
    }; // ← ここで借用が切れる。以降の再入は borrow() できる

    if let Some(window) = relayout {
        super::dispatch::layout_edit(window);
    }
    if copy_feedback_cleared {
        invalidate_search_bar(window, dpi);
    }

    let Some(list) = list else {
        return;
    };
    populate_list(list, &labels, &rows);
    if let Some(row) = path_select {
        super::input::select_at(Some(list), row);
    }
    super::path_browse::ensure_list(state, &query);
}

/// `az pr` / `az wit` / `az pipeline` の説明行。解釈した属性の札
/// (`azure_attribute_notice`) を、取得範囲の説明 (`detail`) の前に置く。
pub(super) fn azure_notice(query: &str, detail: Option<&str>) -> Option<String> {
    match (crate::quick_launch::azure_attribute_notice(query), detail) {
        (Some(filters), Some(detail)) => Some(format!("{filters}  ·  {detail}")),
        (filters, detail) => filters.or_else(|| detail.map(str::to_string)),
    }
}

fn azure_cache_notice(query: &str) -> Option<&'static str> {
    match azure_command(query)? {
        (AzureCommand::PullRequests(filter), _) if !filter.status_explicit => {
            Some("Cached PRs: all states. Ctrl+Enter: Active PRs, titles only.")
        }
        (AzureCommand::PullRequests(_), _) => {
            Some("Cached PRs. Ctrl+Enter: live, titles only (history up to 1 year / 2,000).")
        }
        (AzureCommand::All, _) if query != crate::quick_launch::AZURE_DEVOPS_PREFIX => {
            Some("Cache: PRs, work items, projects. Ctrl+Enter: Active PRs, work items, pipelines.")
        }
        (AzureCommand::Pipelines(_), _) => {
            Some("Live only: up to 1,000 definitions and 100 recent builds per project.")
        }
        _ => None,
    }
}

/// `f ` プレフィックスに入った。Everything へ非同期クエリを送り、
/// 結果が届くまでの間はリストを空にする。
///
/// Everything 未起動・設定で無効の場合は何も送らず空のまま。
/// 空の検索語 (`f ` だけ) はクエリを送らない — 全件検索は重く、
/// タイプの途中で毎回投げると Everything 側の応答待ちが積み上がる。
pub(super) fn start_everything_query(state: &RefCell<State>, text: &str) {
    let (window, list, enabled, flags, reply_id, relayout) = {
        let mut state = state.borrow_mut();
        let relayout = super::dispatch::set_everything_active(&mut state, true);
        state.previous_query = None;
        state.highlight_term.clear();
        state.results.clear();
        state.rows.clear();
        state.everything_reply_id = next_everything_reply_id(state.everything_reply_id);
        (
            state.window,
            state.list,
            state.everything_enabled,
            state.everything_flags,
            state.everything_reply_id,
            relayout,
        )
    };
    if let Some(window) = relayout {
        super::dispatch::layout_edit(window);
    }
    if let Some(list) = list {
        populate_list(list, &[], &[]);
    }
    let (Some(window), true, false) = (window, enabled, text.is_empty()) else {
        return;
    };
    crate::everything::query(window, reply_id, text, EVERYTHING_MAX_RESULTS, flags);
}

/// Everything から届いた `WM_COPYDATA` を結果リストへ反映する。
///
/// `f ` を抜けていれば `update_results` が `everything_active` を
/// 下ろしているので、届いた結果はここでは扱わず捨てる (プレフィックスが
/// 外れた後に遅延到着した応答が、無関係な検索結果へ紛れ込むのを防ぐ)。
pub(super) fn handle_everything_results(reply_id: u32, data: &[u8]) {
    let parsed = crate::everything::parse_results(data);
    let outcome = STATE.with(|s| {
        let mut state = s.borrow_mut();
        if !accepts_everything_reply(state.everything_active, state.everything_reply_id, reply_id) {
            return None;
        }
        state.results = parsed
            .into_iter()
            .map(|item| crate::quick_launch::Entry {
                azure: None,
                name: item.name,
                breadcrumb: String::new(),
                path: item.path,
                action: if item.is_folder {
                    crate::quick_launch::Action::OpenFolder(OpenMode::NewWindow)
                } else {
                    crate::quick_launch::Action::OpenWithDefaultHandler
                },
                branch: None,
            })
            .collect();
        let (labels, rows) = build_rows(&state.results, &[]);
        state.rows = rows.clone();
        Some((state.list, labels, rows))
    });
    let Some((list, labels, rows)) = outcome else {
        return;
    };
    if let Some(list) = list {
        populate_list(list, &labels, &rows);
    }
}

pub(super) fn next_everything_reply_id(current: u32) -> u32 {
    current
        .checked_add(1)
        .filter(|next| *next >= EVERYTHING_REPLY_ID_START)
        .unwrap_or(EVERYTHING_REPLY_ID_START)
}

pub(super) fn next_azure_reply_id(current: u32) -> u32 {
    current.checked_add(1).filter(|id| *id != 0).unwrap_or(1)
}

pub(super) fn accepts_everything_reply(active: bool, expected: u32, received: u32) -> bool {
    active && expected == received
}

/// `refined_search_term` の結果に、前回の結果件数による安全条件を足す。
///
/// `state.results` は表示上限 (`MAX_LIST_RESULTS`) で切り詰め済みのことが
/// ある。切り詰めが起きていた回に前回の結果だけを母集団にすると、切り詰めで
/// 落ちた候補 (絞り込みで本来上位に来るはずのもの) を拾えない。切り詰めが
/// 起きていない (`previous_results_len < MAX_LIST_RESULTS`) ときだけ最適化を
/// 使い、それ以外は全候補への再検索に倒す。
pub(super) fn refinable_search_term<'a>(
    previous_query: Option<&str>,
    current: &'a str,
    previous_results_len: usize,
) -> Option<&'a str> {
    if previous_results_len >= MAX_LIST_RESULTS {
        return None;
    }
    refined_search_term(previous_query?, current)
}

/// 前回の検索結果だけを対象にしても漏れがない場合の、今回の検索語を返す。
///
/// 通常検索と `b ` / `h ` / `w ` / `a ` / `ps ` / `ed ` の同一モードでは、入力末尾への文字追加で
/// ローマ字のかな変換も前方一致を保つ場合だけ再利用できる。
/// Everything と Azure DevOps は別経路なので対象外にする。
fn refined_search_term<'a>(previous: &str, current: &'a str) -> Option<&'a str> {
    let (previous_scope, previous_term) = local_search_scope(previous)?;
    let (current_scope, current_term) = local_search_scope(current)?;
    (previous_scope == current_scope
        && !previous_term.is_empty()
        && current_term.len() > previous_term.len()
        && current_term.starts_with(previous_term)
        && crate::romaji::to_hiragana(current_term)
            .starts_with(&crate::romaji::to_hiragana(previous_term)))
    .then_some(current_term)
}

fn local_search_scope(query: &str) -> Option<(&'static str, &str)> {
    if query.starts_with(crate::quick_launch::EVERYTHING_PREFIX)
        || query.starts_with(crate::quick_launch::AZURE_DEVOPS_PREFIX)
        || query.starts_with(crate::quick_launch::KILL_PROCESS_PREFIX)
        || query.starts_with(crate::quick_launch::WORKSPACE_PREFIX)
        || query.starts_with(crate::quick_launch::AGENT_SESSIONS_PREFIX)
        || query.starts_with(crate::quick_launch::ALIAS_LIST_PREFIX)
        // Windows 設定の照合キーワードは表示用の Entry には含まれない
        || query.starts_with(crate::quick_launch::WINDOWS_SETTINGS_PREFIX)
        // `?` の一覧は `??` の Web 検索の母集団にならない
        || query.starts_with(crate::quick_launch::PREFIX_LIST_QUERY)
    {
        return None;
    }
    if let Some(term) = query.strip_prefix("b ") {
        Some(("bookmarks", term))
    } else if let Some(term) = query.strip_prefix("h ") {
        Some(("history", term))
    } else if let Some(term) = query.strip_prefix("w ") {
        Some(("windows", term))
    } else if let Some(term) = query.strip_prefix("a ") {
        Some(("apps", term))
    } else if let Some(term) = query.strip_prefix("t ") {
        Some(("tabs", term))
    } else if let Some(term) = query.strip_prefix("ps ") {
        Some(("terminal", term))
    } else if let Some(term) = query.strip_prefix("ed ") {
        Some(("editor", term))
    } else if let Some(term) = query.strip_prefix(crate::quick_launch::CODEX_PREFIX) {
        Some(("codex", term))
    } else {
        Some(("normal", query))
    }
}
