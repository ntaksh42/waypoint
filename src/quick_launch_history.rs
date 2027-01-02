//! Quick Launch で選んだ項目の履歴。使用頻度順の並び替えに使う。
//!
//! `dynamic.rs` の Recent/Frequent Folders 用 history とは別ファイル。
//! あちらは Windows の実ファイルシステム走査が元になっており、
//! Quick Launch 上での選択そのものは記録していない。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::quick_launch::{Action, Entry};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct History {
    #[serde(default)]
    entries: HashMap<String, HistoryEntry>,
    /// 検索語ごとの選択 (FR-9.5.4)。キーは `"{検索語}\t{kind}|{path}"`。
    #[serde(default)]
    query_picks: HashMap<String, HistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryEntry {
    count: u64,
    last_used: u64,
}

static HISTORY_RECORDER: HistoryRecorder = HistoryRecorder {
    write: Mutex::new(()),
    latest: Mutex::new(None),
};

#[derive(Default)]
struct HistoryRecorder {
    write: Mutex<()>,
    latest: Mutex<Option<Ranking>>,
}

fn history_path() -> Option<PathBuf> {
    dirs::config_dir().map(|path| path.join("waypoint").join("quick_launch_history.json"))
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn load() -> History {
    let Some(path) = history_path() else {
        return History::default();
    };
    load_from(&path).unwrap_or_else(|e| {
        crate::panic_log::record(&format!("failed to load quick launch history: {e}"));
        History::default()
    })
}

fn load_from(path: &Path) -> std::io::Result<History> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(History::default()),
        Err(e) => return Err(e),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(std::io::Error::other)
}

fn save(history: &History, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // 人が読む設定ではないので pretty にしない (書き込み量とパース量を減らす)
    let text = serde_json::to_string(history).map_err(std::io::Error::other)?;
    crate::config::write_atomic(path, &text)
}

/// 最終選択からこの期間を過ぎた項目は履歴から外す。
const MAX_AGE_SECS: u64 = 365 * 24 * 60 * 60;
/// 履歴の件数上限。超えた分は最終選択が古いものから落とす。
const MAX_ENTRIES: usize = 5000;
/// 検索語と候補の組の件数上限。落とす順は `MAX_ENTRIES` と同じ。
const MAX_QUERY_PICKS: usize = 2000;

/// 古い項目と上限を超えた項目を取り除く。履歴は選ぶたびに増える一方で、
/// 読み込み・保存は全件を対象にするため、放置すると毎回のコストが伸び続ける。
fn prune(history: &mut History, now: u64) {
    prune_records(&mut history.entries, MAX_ENTRIES, now);
    prune_records(&mut history.query_picks, MAX_QUERY_PICKS, now);
}

fn prune_records(records: &mut HashMap<String, HistoryEntry>, limit: usize, now: u64) {
    // 未来の時刻で期限切れや上限追い出しを回避しないよう、現在時刻までに丸める。
    for record in records.values_mut() {
        record.last_used = record.last_used.min(now);
    }
    records.retain(|_, record| now.saturating_sub(record.last_used) <= MAX_AGE_SECS);
    let excess = records.len().saturating_sub(limit);
    if excess == 0 {
        return;
    }
    let mut by_age: Vec<(u64, String)> = records
        .iter()
        .map(|(key, record)| (record.last_used, key.clone()))
        .collect();
    by_age.sort_unstable();
    for (_, key) in by_age.into_iter().take(excess) {
        records.remove(&key);
    }
}

/// 履歴に記録する対象の action か判定し、キーの種別プレフィックスを返す。
/// `FocusWindow` は hwnd がプロセスをまたいで安定しないため対象外。
pub(crate) fn key_kind(action: &Action) -> Option<&'static str> {
    match action {
        Action::OpenFolder(_) => Some("folder"),
        Action::OpenUrl(_) => Some("url"),
        Action::OpenWithDefaultHandler => Some("default"),
        Action::LaunchApp => Some("app"),
        Action::OpenWindowsSetting => Some("setting"),
        Action::OpenInTerminal => Some("terminal"),
        Action::OpenInEditor(_) => Some("editor"),
        Action::OpenEditorWorkspace(..) => None,
        Action::OpenClaudeCode(_) | Action::OpenCodex | Action::ResumeAgentSession(..) => None,
        Action::FocusWindow(_)
        | Action::FocusAliasedWindow(_)
        | Action::FocusBrowserTab(_)
        | Action::ReplaceQuery(_)
        | Action::AzureLiveWorkItemSearch { .. }
        | Action::AzureLivePullRequestSearch { .. }
        | Action::AzureLivePipelineSearch { .. }
        | Action::AzureOptimize
        | Action::OpenSettings
        | Action::OpenBookmarkEditor
        | Action::OpenHelp
        | Action::OpenTabSetupGuide
        // 検索語は毎回異なりうるので記録しない (FR-9.21)
        | Action::WebSearch
        | Action::CopyResult
        | Action::MenuOperation(_)
        // PID はプロセス再起動のたびに変わるため FocusWindow と同様に対象外
        | Action::KillProcess(_) => None,
    }
}

/// 選択した entry を安定なキーへ変換する。
///
/// Windows のパスは大小文字を区別しないため、同じ対象が config 項目と
/// Everything の検索結果など出所の違いで異なる大小文字で現れることが
/// ある (`quick_launch::dedup_by_path` が索引側で行っている正規化と
/// 同じ理由)。小文字化しないと同一対象の使用回数が分裂し、頻度ランキング
/// が正しく積算されない。URL のパス・クエリは大小文字を区別するため元の綴りを使う。
pub(crate) fn key_for(entry: &Entry) -> Option<String> {
    let kind = key_kind(&entry.action)?;
    let path = if kind == "url" {
        entry.path.clone()
    } else {
        entry.path.to_lowercase()
    };
    Some(format!("{kind}|{path}"))
}

/// `query` と入力して `entry` を選んだことを数えるキー (FR-9.5.4)。学習しない
/// 入力と、履歴に記録しない候補では `None`。
pub(crate) fn pick_key(query: &str, entry: &Entry) -> Option<String> {
    let query = crate::quick_launch::learnable_query(query)?;
    Some(format!("{query}\t{}", key_for(entry)?))
}

/// JSON 永続化用のキー (`"{kind}|{path}"`) を kind と path に戻す。
/// パスは小文字化済みだが、URL は元の綴りを保持する。
/// 保存側は既存フォーマットのまま (旧バージョンとの互換性)、`Ranking` の
/// 内部表現だけを kind 別の `HashMap` に分けるための変換。
fn split_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('|')
}

/// 選択をバックグラウンドスレッドで記録する。
///
/// 記録は次回以降の並び順にしか影響しないので、書き終わるのを待つ理由が
/// 無い。待つと保存の `REPLACEFILE_WRITE_THROUGH` によるディスク flush
/// (実測 18.8ms) がそのまま「選んでから実際にフォルダ・アプリが開くまで」の
/// 遅延になる (読み込みは 0.049ms で誤差)。
///
/// スレッドは投げっぱなしにする。書き込みが失敗しても次回の記録で
/// 上書きされるだけなので、待って確認する意味が無い。プロセスが直後に
/// 終了した場合は最後の 1 件を落とすが、頻度ランキングの 1 カウントなので
/// 実害が無い。
///
/// 読み込みから置き換えまでを直列化し、並行した選択でもカウントを失わない。
///
/// `pick` は選んだときの入力と候補の組 (`pick_key`)。使用回数とは別に数える。
pub fn record_async(entry: &Entry, pick: Option<String>) {
    // Entry は呼び出し元スレッドが所有するので、キーだけ取り出して渡す
    let Some(key) = key_for(entry) else {
        return;
    };
    std::thread::spawn(move || record_key(key, pick));
}

/// キー 1 件ぶんの使用回数と最終選択時刻を更新して保存する。
/// 呼び出し元スレッドで同期に I/O する。
fn record_key(key: String, pick: Option<String>) {
    if let Some(path) = history_path() {
        HISTORY_RECORDER.record(key, pick, &path);
    }
}

fn count_selection(records: &mut HashMap<String, HistoryEntry>, key: String, now: u64) {
    let record = records.entry(key).or_insert(HistoryEntry {
        count: 0,
        last_used: 0,
    });
    record.count = record.count.saturating_add(1);
    record.last_used = now;
}

impl HistoryRecorder {
    fn record(&self, key: String, pick: Option<String>, path: &Path) {
        let _write = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let now = current_unix_secs();
        let mut history = match load_from(path) {
            Ok(history) => history,
            Err(e) => {
                // 読込/解析失敗時に空で上書きすると履歴と .bak.json を失うため中断する。
                crate::panic_log::record(&format!("failed to load quick launch history: {e}"));
                return;
            }
        };
        if let Some(pick) = pick {
            count_selection(&mut history.query_picks, pick, now);
        }
        count_selection(&mut history.entries, key, now);
        prune(&mut history, now);
        if save(&history, path).is_ok() {
            let ranking = Ranking::from_history_at(history, now);
            // 変換と古い索引の破棄はロックの外で行い、表示時は Arc を取得するだけ。
            let old = self
                .latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(ranking);
            drop(old);
        }
    }

    fn latest(&self) -> Option<Ranking> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// ベンチ用。`record_async` の同期版 (スレッドを挟まず測るため)。
#[cfg(test)]
pub fn record_blocking(entry: &Entry) {
    if let Some(key) = key_for(entry) {
        record_key(key, None);
    }
}

/// kind → path → 選択の記録。
type RecordsByKind = HashMap<&'static str, HashMap<String, HistoryEntry>>;

/// (使用回数, 最終選択) の順位。小さいほど優先し、未選択は `UNUSED`。
pub(crate) type UsageRank = (u64, u64);
const UNUSED: UsageRank = (u64::MAX, u64::MAX);

/// `"{kind}|{path}"` の記録を kind 別の表へ入れる。未知の kind は捨てる。
fn insert_record(records: &mut RecordsByKind, key: &str, record: HistoryEntry) {
    if let Some((kind, path)) = split_key(key)
        && let Some(kind) = normalize_kind(kind)
    {
        records
            .entry(kind)
            .or_default()
            .insert(path.to_string(), record);
    }
}

fn rank_in(records: &RecordsByKind, entry: &Entry, path_lower: &str, now: u64) -> UsageRank {
    let Some(kind) = key_kind(&entry.action) else {
        return UNUSED;
    };
    let Some(by_path) = records.get(kind) else {
        return UNUSED;
    };
    let record = if kind == "url" {
        by_path.get(&entry.path)
    } else if path_lower.is_empty() {
        // 名前だけで照合する候補 (Windows 設定) の検索キーはパスを持たない
        by_path.get(&entry.path.to_lowercase())
    } else {
        by_path.get(path_lower)
    };
    match record {
        Some(record) => (
            u64::MAX - record.count,
            u64::MAX - record.last_used.min(now),
        ),
        None => UNUSED,
    }
}

/// 使用頻度・最終選択時刻の順位。小さいほど優先してソート先頭に出す。
/// 未選択の項目は最大値になり、常に選択済みの項目より後ろに回る。
///
/// `kind` (folder/url/default/app) で外側を分け、内側は `path_lower` を
/// そのままキーにする 2 段構成。検索は候補 1 件につき 1 回、キー入力の
/// たびに全一致候補ぶん呼ばれるため (`quick_launch::search::score_entry`)、
/// フラットな `"{kind}|{path}"` 結合キーだと参照のたびに `format!` の
/// ヒープ確保が発生していた。`path_lower` は呼び出し側で事前計算済みなので、
/// 内側マップを path_lower で直接引ければ確保なしでルックアップできる
/// (1万件規模の候補で実測、空クエリ/プレフィックス検索時に体感差)。
#[derive(Debug, Clone)]
pub struct Ranking {
    entries: Arc<RecordsByKind>,
    /// 検索語ごとの選択 (FR-9.5.4)。
    query_picks: Arc<HashMap<String, Arc<RecordsByKind>>>,
    /// `for_query` で選んだ、今の入力での選択。
    picks: Option<Arc<RecordsByKind>>,
    /// 未来の `last_used` が先頭に張り付かないよう丸める基準時刻。
    now: u64,
}

impl Default for Ranking {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
            query_picks: Arc::default(),
            picks: None,
            now: u64::MAX,
        }
    }
}

impl Ranking {
    pub fn load() -> Self {
        Self::latest().unwrap_or_else(|| Self::from_history(load()))
    }

    pub(crate) fn latest() -> Option<Self> {
        HISTORY_RECORDER.latest()
    }

    fn from_history(history: History) -> Self {
        Self::from_history_at(history, current_unix_secs())
    }

    fn from_history_at(history: History, now: u64) -> Self {
        let mut entries = RecordsByKind::new();
        for (key, record) in history.entries {
            insert_record(&mut entries, &key, record);
        }
        let mut query_picks: HashMap<String, RecordsByKind> = HashMap::new();
        for (key, record) in history.query_picks {
            if let Some((query, key)) = key.split_once('\t') {
                let picks = query_picks.entry(query.to_string()).or_default();
                insert_record(picks, key, record);
            }
        }
        Self {
            entries: Arc::new(entries),
            query_picks: Arc::new(
                query_picks
                    .into_iter()
                    .map(|(query, picks)| (query, Arc::new(picks)))
                    .collect(),
            ),
            picks: None,
            now,
        }
    }

    /// `query` (プレフィックスを含む入力全体) での選択を `pick_rank` に反映した
    /// 順位を返す。入力ごとに 1 回だけ呼び、候補ごとに検索語を引かせない。
    pub(crate) fn for_query(&self, query: &str) -> Self {
        let picks = if self.query_picks.is_empty() {
            None
        } else {
            crate::quick_launch::learnable_query(query)
                .and_then(|query| self.query_picks.get(&query).cloned())
        };
        Self {
            picks,
            ..self.clone()
        }
    }

    /// 今の入力で選んだ回数の順位 (FR-9.5.4)。値の意味は `rank_lower` と同じ。
    pub(crate) fn pick_rank(&self, entry: &Entry, path_lower: &str) -> UsageRank {
        self.picks
            .as_ref()
            .map_or(UNUSED, |picks| rank_in(picks, entry, path_lower, self.now))
    }

    /// (使用回数の少ない順, 最終選択が古い順) のタプル。
    /// 未選択の項目は `(u64::MAX, u64::MAX)` で必ず最後に回る。
    ///
    /// `path_lower` は呼び出し側が既に小文字化済みの path を渡す。検索の
    /// スコアリング経路 (`quick_launch::search::score_entry`) は候補ごとに
    /// `LowerKeys` で path を事前計算済みのため、ここで
    /// `entry.path.to_lowercase()` を再アロケーションすると事前計算の意味が
    /// 薄れる (候補数百件規模でキー入力のたびに走る経路のため、実測で
    /// 体感できる差になる)。URL の場合は元の `entry.path` で参照する。
    pub fn rank_lower(&self, entry: &Entry, path_lower: &str) -> (u64, u64) {
        rank_in(&self.entries, entry, path_lower, self.now)
    }

    /// テスト専用。`query` と入力して entry を選んだ回数を直接与える。
    #[cfg(test)]
    pub fn with_pick(mut self, query: &str, entry: &Entry, count: u64) -> Self {
        let query = crate::quick_launch::learnable_query(query).expect("learnable query");
        let picks = Arc::make_mut(&mut self.query_picks)
            .entry(query)
            .or_default();
        insert_record(
            Arc::make_mut(picks),
            &key_for(entry).expect("recorded entry"),
            HistoryEntry {
                count,
                last_used: 1,
            },
        );
        self
    }

    /// テスト専用。ファイル I/O を経由せず、entry を選んだ回数を直接与える。
    #[cfg(test)]
    pub fn with_selection(mut self, entry: &Entry, count: u64, last_used: u64) -> Self {
        if let Some(kind) = key_kind(&entry.action) {
            let path = if kind == "url" {
                entry.path.clone()
            } else {
                entry.path.to_lowercase()
            };
            Arc::make_mut(&mut self.entries)
                .entry(kind)
                .or_default()
                .insert(path, HistoryEntry { count, last_used });
        }
        self
    }
}

#[cfg(test)]
mod tests;

/// `load()` (JSON 経由) が返す kind は `key_kind` と同じ固定文字列のはずだが、
/// 版違いの永続化ファイルで不明な kind が混じっても `&'static str` の
/// 表に正規化してから使う (未知の kind は握りつぶす)。
fn normalize_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "folder" => Some("folder"),
        "url" => Some("url"),
        "default" => Some("default"),
        "app" => Some("app"),
        "terminal" => Some("terminal"),
        "editor" => Some("editor"),
        "setting" => Some("setting"),
        _ => None,
    }
}

/// ベンチ用。`record` の内訳を測るために load / save を個別に呼ぶ。
#[cfg(test)]
pub mod bench_parts {
    use super::*;

    pub fn load_len() -> usize {
        load().entries.len()
    }

    /// 読み込んだ内容をそのまま保存し直す (更新は挟まない)。
    pub fn save_roundtrip() -> usize {
        let history = load();
        if let Some(path) = history_path() {
            let _ = save(&history, &path);
        }
        history.entries.len()
    }
}
