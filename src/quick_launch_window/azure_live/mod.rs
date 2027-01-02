//! Azure DevOps の Live 検索 (`az `、FR-9.18)。
//!
//! 3 種別が共有する gate・集約バッファ・結果反映と `Ctrl+Enter` の振り分けを置く。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::HSTRING;

use super::search::{build_rows, populate_empty_message, populate_list};
use super::{MAX_LIST_RESULTS, RowKind, STATE, State};
use crate::quick_launch::Entry;

mod pipeline;
mod pull_request;
mod work_item;

// `accepts_azure_*_reply` は種別ごとのハンドラが自分で使うだけなので
// 再エクスポートしない。Work Item のものだけはテストが直接叩く。
pub(super) use pipeline::{
    handle_azure_pipeline_results, live_pipeline_search_entry, start_azure_pipeline_live_search,
};
pub(super) use pull_request::{
    handle_azure_pull_request_results, live_pull_request_search_entry, missing_azure_item_id,
    missing_azure_pull_request_id, start_azure_pull_request_live_search,
};
pub(super) use work_item::{
    handle_azure_work_item_results, missing_azure_work_item_id, start_azure_work_item_live_search,
    start_azure_work_item_query, work_item_lookup_entry,
};
// 応答 ID の照合はハンドラ内で完結するので通常ビルドでは再エクスポートしない。
// テストだけが直接叩く (stale な応答を捨てる条件の確認)。
#[cfg(test)]
pub(super) use work_item::{accepts_azure_work_item_reply, filtered_live_message};

const LIVE_SEARCH_COOLDOWN: Duration = Duration::from_secs(2);

/// `Ctrl+Enter` による Azure Live 検索が抑止された理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SuppressReason {
    AlreadyRunning,
    Cooldown,
}

impl SuppressReason {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::AlreadyRunning => "Searching… (already running)",
            Self::Cooldown => "Just updated — wait a moment to search again",
        }
    }
}

/// `LiveSearchGate::try_start_with_reason` の判定結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StartDecision {
    Allow,
    AlreadyRunning,
    Cooldown,
}

/// `Ctrl+Enter` による Azure Live 検索の開始結果。
///
/// Azure コマンドではあるが、既存検索の実行中・クールダウン中などで開始を
/// 抑止した場合は通常の候補実行へフォールバックしてはいけない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AzureLiveSearchStart {
    Started,
    Suppressed(Option<SuppressReason>),
    NotApplicable,
}

/// Live 検索の種別。`az <query>` (サブコマンド無し) は 3 種を同時に投げる
/// ため、実行中フラグとクールダウンを種別ごとに独立させる。1 本の gate を
/// 共有すると、同時に投げた 2 本目以降が自分自身に弾かれる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LiveSearchKind {
    WorkItems,
    PullRequests,
    Pipelines,
}

impl LiveSearchKind {
    fn slot(self) -> usize {
        match self {
            LiveSearchKind::WorkItems => 0,
            LiveSearchKind::PullRequests => 1,
            LiveSearchKind::Pipelines => 2,
        }
    }
}

#[derive(Default)]
struct LiveSearchSlot {
    active_key: Option<String>,
    last_finished: Option<(String, Instant)>,
}

#[derive(Default)]
pub(super) struct LiveSearchGate {
    slots: [LiveSearchSlot; 3],
}

impl LiveSearchGate {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn try_start(&mut self, kind: LiveSearchKind, key: &str, now: Instant) -> bool {
        self.try_start_with_reason(kind, key, now) == StartDecision::Allow
    }

    pub(super) fn try_start_with_reason(
        &mut self,
        kind: LiveSearchKind,
        key: &str,
        now: Instant,
    ) -> StartDecision {
        let key = key
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let slot = &mut self.slots[kind.slot()];
        if slot.active_key.is_some() {
            return StartDecision::AlreadyRunning;
        }
        if slot
            .last_finished
            .as_ref()
            .is_some_and(|(previous, finished)| {
                previous == &key && now.duration_since(*finished) < LIVE_SEARCH_COOLDOWN
            })
        {
            return StartDecision::Cooldown;
        }
        slot.active_key = Some(key);
        StartDecision::Allow
    }

    pub(super) fn finish(&mut self, kind: LiveSearchKind, now: Instant) {
        let slot = &mut self.slots[kind.slot()];
        if let Some(key) = slot.active_key.take() {
            slot.last_finished = Some((key, now));
        }
    }
}

/// `az <query>` (サブコマンド無し) の `Ctrl+Enter` で 3 種の Live 検索を
/// 同時に投げたときの集約先。到着した種別から順に結果を積み、まだ応答が
/// 残っている間も届いた分だけ表示する (全種そろうまで空白にしない)。
#[derive(Default)]
pub(super) struct CombinedLiveSearch {
    pending: usize,
    work_items: Vec<Entry>,
    pull_requests: Vec<Entry>,
    pipelines: Vec<Entry>,
    /// 1 種でも結果を返したか。全種 0 件のときだけ「見つからない」を出す。
    messages: Vec<String>,
}

impl CombinedLiveSearch {
    pub(super) fn new(pending: usize) -> Self {
        Self {
            pending,
            ..Self::default()
        }
    }

    /// 1 種別の応答を取り込む。戻り値は表示に使う (候補一覧, 説明文)。
    pub(super) fn absorb(
        &mut self,
        kind: LiveSearchKind,
        candidates: Vec<Entry>,
        message: Option<String>,
    ) -> (Vec<Entry>, Option<String>) {
        match kind {
            LiveSearchKind::WorkItems => self.work_items = candidates,
            LiveSearchKind::PullRequests => self.pull_requests = candidates,
            LiveSearchKind::Pipelines => self.pipelines = candidates,
        }
        if let Some(message) = message {
            self.messages.push(message);
            self.messages.sort_by_key(|message| {
                !message.starts_with("Partial results")
                    && !message.starts_with("Search unavailable")
            });
        }
        self.pending = self.pending.saturating_sub(1);
        let (merged, overflow) = merge_fairly(
            &self.pull_requests,
            &self.work_items,
            &self.pipelines,
            MAX_LIST_RESULTS,
        );
        let mut message_parts = self.messages.clone();
        if overflow > 0 {
            message_parts.push(format!(
                "+{overflow} more — refine the query or use az pr / az wit / az pipeline"
            ));
        }
        let message = if !merged.is_empty() {
            (!message_parts.is_empty()).then(|| message_parts.join(" / "))
        } else if self.pending > 0 {
            Some("Searching Azure DevOps…".to_string())
        } else if message_parts.is_empty() {
            Some("No Azure DevOps results.".to_string())
        } else {
            Some(message_parts.join(" / "))
        };
        (merged, message)
    }
}

/// 3 種別の結果から公平に枠を配分する (PR → Work Item → Pipeline の順)。
/// まず各種別に `limit / 3` 枠ずつ割り当て、余り枠は未配分が残っている種別へ
/// 順送りして、空や少数の種別で枠を無駄にしない。
fn merge_fairly(
    pull_requests: &[Entry],
    work_items: &[Entry],
    pipelines: &[Entry],
    limit: usize,
) -> (Vec<Entry>, usize) {
    let kinds = [pull_requests, work_items, pipelines];
    let total_available: usize = kinds.iter().map(|items| items.len()).sum();
    let quota = limit / kinds.len();
    let mut counts = kinds.map(|items| items.len().min(quota));
    let mut remaining = limit.saturating_sub(counts.iter().sum::<usize>());
    for (count, items) in counts.iter_mut().zip(kinds.iter()) {
        if remaining == 0 {
            break;
        }
        let extra = items.len().saturating_sub(*count).min(remaining);
        *count += extra;
        remaining -= extra;
    }
    let merged: Vec<Entry> = pull_requests
        .iter()
        .take(counts[0])
        .chain(work_items.iter().take(counts[1]))
        .chain(pipelines.iter().take(counts[2]))
        .cloned()
        .collect();
    let overflow = total_available.saturating_sub(merged.len());
    (merged, overflow)
}

/// `az optimize` に入った。検索対象を持たないコマンドなので、確定候補を
/// 1 件だけ表示する (Enter または選択で `AzureOptimize` が走る)。
pub(super) fn show_azure_suggest_entry(state: &RefCell<State>) {
    let (list, labels, rows) = {
        let mut state = state.borrow_mut();
        state.everything_active = false;
        state.azure_work_items_active = false;
        state.previous_query = None;
        state.highlight_term.clear();
        state.empty_message = None;
        state.results = vec![crate::quick_launch::azure_suggest_entry()];
        let (labels, rows) = build_rows(&state.results, &[]);
        state.rows = rows.clone();
        (state.list, labels, rows)
    };
    let Some(list) = list else {
        return;
    };
    populate_list(list, &labels, &rows);
}

/// Live 検索の応答を `State` へ反映する。集約モード (`az <query>`) では
/// 種別ごとの結果をマージし、単独種別なら従来どおり丸ごと置き換える。
/// 戻り値は借用解放後にリストへ流し込むための (labels, rows, message)。
pub(super) fn apply_live_results(
    state: &mut State,
    kind: LiveSearchKind,
    candidates: Vec<Entry>,
    message: Option<String>,
) -> (Vec<HSTRING>, Vec<RowKind>, Option<String>) {
    if let Some(mut combined) = state.azure_live_combined.take() {
        let (merged, message) = combined.absorb(kind, candidates, message);
        // まだ応答待ちの種別があれば集約を戻して次の到着に備える
        if combined.pending > 0 {
            state.azure_live_combined = Some(combined);
        }
        state.results = merged;
        state.empty_message = message;
    } else {
        state.results = candidates;
        state.empty_message = message;
    }
    state.azure_live_shown = true;
    let (labels, rows) = build_rows(&state.results, &[]);
    let (labels, rows) = super::list::with_message(labels, rows, state.empty_message.as_deref());
    state.rows = rows.clone();
    (labels, rows, state.empty_message.clone())
}

pub(super) fn show_disabled_message(
    state: &RefCell<State>,
    list: windows::Win32::Foundation::HWND,
) {
    const MESSAGE: &str = "Azure DevOps search is disabled in Settings.";
    {
        let mut state = state.borrow_mut();
        state.empty_message = Some(MESSAGE.to_string());
        state.rows = vec![RowKind::Message];
    }
    populate_empty_message(list, Some(MESSAGE));
}

pub(super) fn set_azure_empty_message(message: &str) {
    let outcome = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.empty_message = Some(message.to_string());
        state.rows = vec![RowKind::Message];
        state.list
    });
    if let Some(list) = outcome {
        populate_empty_message(list, Some(message));
    }
}

pub(super) fn show_suppression_message(state: &RefCell<State>, reason: SuppressReason) {
    use windows::Win32::{
        Foundation::WPARAM,
        UI::WindowsAndMessaging::{LB_SETCURSEL, SendMessageW},
    };
    let message = reason.message();
    let (list, labels, rows, prev_item) = {
        let mut state = state.borrow_mut();
        // 既存の empty_message・結果・集約状態・実行中フラグは残し、案内行だけ先頭に添える
        let prev_item =
            super::input::current_selection(state.list).and_then(|row| match state.rows.get(row) {
                Some(RowKind::Item(i)) => Some(*i),
                _ => None,
            });
        let base = state.empty_message.as_deref().and_then(|s| {
            let s = s
                .strip_prefix(SuppressReason::AlreadyRunning.message())
                .or_else(|| s.strip_prefix(SuppressReason::Cooldown.message()))
                .map_or(s, |r| r.strip_prefix("  |  ").unwrap_or(r));
            (!s.is_empty()).then_some(s)
        });
        let display = match (base, state.results.is_empty()) {
            (Some(existing), false) => format!("{message}  |  {existing}"),
            _ => message.to_string(),
        };
        state.empty_message = Some(display.clone());
        let (labels, rows) = build_rows(&state.results, &[]);
        let (labels, rows) = super::list::with_message(labels, rows, Some(&display));
        state.rows = rows.clone();
        (state.list, labels, rows, prev_item)
    };
    if let Some(list) = list {
        populate_list(list, &labels, &rows);
        if let Some(item_idx) = prev_item
            && let Some(row) = rows
                .iter()
                .position(|r| matches!(r, RowKind::Item(i) if *i == item_idx))
        {
            unsafe {
                let _ = SendMessageW(list, LB_SETCURSEL, Some(WPARAM(row)), None);
            }
        }
    }
}

pub(super) fn suppress_reason(decision: StartDecision) -> Option<SuppressReason> {
    match decision {
        StartDecision::Allow => None,
        StartDecision::AlreadyRunning => Some(SuppressReason::AlreadyRunning),
        StartDecision::Cooldown => Some(SuppressReason::Cooldown),
    }
}

/// `Ctrl+Enter` を現在の `az` サブコマンドに対応する Live 検索へ振り分ける。
pub(super) fn start_azure_live_search_for_query(
    state: &RefCell<State>,
    query: &str,
) -> AzureLiveSearchStart {
    let Some(request) = crate::quick_launch::azure_live_request(query) else {
        return AzureLiveSearchStart::NotApplicable;
    };
    match request {
        crate::quick_launch::AzureLiveRequest::AllKinds { query } => {
            try_start_azure_combined_live_search(state, &query)
        }
        crate::quick_launch::AzureLiveRequest::WorkItems { filter, query } => {
            work_item::try_start_azure_work_item_live_search(state, filter, &query)
        }
        crate::quick_launch::AzureLiveRequest::PullRequests { filter, query } => {
            pull_request::try_start_azure_pull_request_live_search(state, filter, &query)
        }
        crate::quick_launch::AzureLiveRequest::Pipelines { filter, query } => {
            pipeline::try_start_azure_pipeline_live_search(state, filter, &query)
        }
    }
}

/// `az <query>` (サブコマンド無し) の `Ctrl+Enter`。PR / Work Item /
/// Pipeline の 3 種を同時に投げ、到着順に結果をマージして表示する
/// (横断検索の一覧と Live 検索の対象を揃えるため)。
///
/// 集約バッファを先に置いてから各 start を呼ぶ。start 側はこのバッファの
/// 有無で「他種別を潰さない」「進捗文言を共通化する」を切り替える。
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn start_azure_combined_live_search(state: &RefCell<State>, query: &str) -> bool {
    matches!(
        try_start_azure_combined_live_search(state, query),
        AzureLiveSearchStart::Started
    )
}

pub(super) fn try_start_azure_combined_live_search(
    state: &RefCell<State>,
    query: &str,
) -> AzureLiveSearchStart {
    let (enabled, has_target, already_combined) = {
        let state = state.borrow();
        (
            state.azure_devops.enabled,
            state.window.is_some() && state.list.is_some(),
            state.azure_live_combined.is_some(),
        )
    };
    if !has_target {
        return AzureLiveSearchStart::Suppressed(None);
    }
    if already_combined {
        show_suppression_message(state, SuppressReason::AlreadyRunning);
        return AzureLiveSearchStart::Suppressed(Some(SuppressReason::AlreadyRunning));
    }
    if !enabled {
        set_azure_empty_message("Azure DevOps search is disabled in Settings.");
        return AzureLiveSearchStart::Suppressed(None);
    }

    // gate が全種を拒否する場合は、それまでの候補と検索状態を残す。
    state.borrow_mut().azure_live_combined = Some(CombinedLiveSearch::new(3));
    let pr_start =
        pull_request::try_start_azure_pull_request_live_search(state, Default::default(), query);
    let wi_start =
        work_item::try_start_azure_work_item_live_search(state, Default::default(), query);
    let pipe_start = pipeline::try_start_azure_pipeline_live_search(
        state,
        crate::quick_launch::PipelineFilter::All,
        query,
    );
    let pr = matches!(pr_start, AzureLiveSearchStart::Started);
    let wi = matches!(wi_start, AzureLiveSearchStart::Started);
    let pipe = matches!(pipe_start, AzureLiveSearchStart::Started);
    if !(pr || wi || pipe) {
        state.borrow_mut().azure_live_combined = None;
        let running = [pr_start, wi_start, pipe_start].iter().any(|s| {
            matches!(
                s,
                AzureLiveSearchStart::Suppressed(Some(SuppressReason::AlreadyRunning))
            )
        });
        let reason = if running {
            SuppressReason::AlreadyRunning
        } else {
            SuppressReason::Cooldown
        };
        show_suppression_message(state, reason);
        return AzureLiveSearchStart::Suppressed(Some(reason));
    }
    let mut state = state.borrow_mut();
    // 開始できた種別の応答だけを、この横断検索に含める。
    state.azure_pull_requests_live_active = pr;
    state.azure_work_items_active = wi;
    state.azure_pipelines_live_active = pipe;
    state.azure_live_shown = false;
    state.results.clear();
    state.highlight_term.clear();
    // 投げられなかった種別の分だけ待ち数を減らす (減らさないと
    // 「Searching…」のまま最後の応答で確定しない)
    if let Some(combined) = state.azure_live_combined.as_mut() {
        combined.pending = usize::from(pr) + usize::from(wi) + usize::from(pipe);
    }
    AzureLiveSearchStart::Started
}

/// 入力が変わった、または別種別の Live 検索を始めるときに、先行応答を
/// 現在の一覧へ反映させない。3 種別は reply_id が独立しているため、
/// 個別フラグを残すと別種別の遅延応答まで有効になってしまう。
///
/// 集約バッファも同時に捨てる。捨てないと、応答が揃う前に入力が変わって
/// 打ち切られた `az <query>` の集約が `Some` のまま残り、次に単独種別の
/// Live 検索 (`az wit foo` など) を投げたときに前の検索の PR / Pipeline が
/// 結果へ混ざる (単独種別の start は集約が `Some` の間、一覧を消さず
/// 他種別の結果を温存する作りのため)。`az <query>` 自身はこの直後に
/// 新しい集約を置き直すので影響しない。
pub(super) fn invalidate_azure_live_searches(state: &mut State) {
    state.azure_live_shown = false;
    state.azure_work_items_active = false;
    state.azure_pull_requests_live_active = false;
    state.azure_pipelines_live_active = false;
    state.azure_live_combined = None;
}

#[cfg(test)]
mod tests;
