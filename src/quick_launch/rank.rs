//! 候補のスコアリングと並べ替え。
//!
//! `search.rs` が 500 行規約を超えたため分離した。`Index` の検索経路
//! (`search.rs`) から呼ばれる、候補集合に対する採点・絞り込み・整列の
//! 実装だけを置く。

use std::cmp::Reverse;

use super::scoring::{match_score, match_score_cheap};
use super::search::{Fields, LowerKeys};
use super::{Action, Entry};
use crate::config::{QuickLaunchSettings, SearchRanking, SearchSource};
use crate::quick_launch_history::{Ranking, UsageRank};

/// スコアリングで fuzzy (tier6〜8) を評価するかどうか。
///
/// fuzzy は Skim の DP で、候補文字列ぶんの `Vec<char>` 確保を伴う。実測で
/// 候補 2000 件に対し 2.3ms と、安価なティア判定 (0.1ms) の 20 倍以上かかる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fuzzy {
    Include,
    Skip,
    /// fuzzy は名前にだけ当てる。`az` 検索用 — breadcrumb と URL は長く、
    /// 語の文字が順に散らばって含まれるだけで大半の候補が一致してしまう。
    NameOnly,
}

/// 安価なティア (0〜5) の一致がこの件数に達したら、fuzzy を評価しない。
///
/// ソートキーの第一要素は tier で、fuzzy は tier6〜8 と必ず tier0〜5 より
/// 下位に並ぶ。表示側 (`quick_launch_window::MAX_LIST_RESULTS` = 24) が
/// 使うのは上位 24 件だけなので、tier5 以下で 24 件揃っていれば fuzzy の
/// 結果は一覧に載り得ず、計算しても捨てるだけになる。
///
/// 表示上限に直結させず余裕を持たせてあるのは、表示側を増やしたときに
/// 静かに候補が減らないようにするため。
const FUZZY_SKIP_THRESHOLD: usize = 64;

/// 候補 1 件のスコア (検索一致の質、今の入力で選んだ回数、Fuzzy スコア、使用履歴)。
pub(crate) type Score = (u8, UsageRank, i64, UsageRank);

/// スコア付きの一致。`rank_matches` へ渡す前の中間表現。
type ScoredMatch<'a> = (Score, usize, &'a Entry);
type MatchRank = ((u8, u8), u8, UsageRank, Reverse<i64>, UsageRank);
type RankedMatch<'a> = ((MatchRank, usize), &'a Entry);

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum SearchOrder {
    #[default]
    OpenTargetsFirst,
    BestMatchFirst,
    Custom([u8; SearchSource::DEFAULT_ORDER.len()]),
}

impl From<&QuickLaunchSettings> for SearchOrder {
    fn from(settings: &QuickLaunchSettings) -> Self {
        match settings.search_ranking {
            SearchRanking::OpenTargetsFirst => Self::OpenTargetsFirst,
            SearchRanking::BestMatchFirst => Self::BestMatchFirst,
            SearchRanking::Custom => {
                let mut priorities = [u8::MAX; SearchSource::DEFAULT_ORDER.len()];
                let mut next = 0;
                for source in settings
                    .search_source_order
                    .iter()
                    .copied()
                    .chain(SearchSource::DEFAULT_ORDER)
                {
                    if let Some(priority) = priorities.get_mut(source as usize)
                        && *priority == u8::MAX
                    {
                        *priority = next;
                        next += 1;
                    }
                }
                Self::Custom(priorities)
            }
        }
    }
}

impl SearchOrder {
    fn priority(self, tier: u8, entry: &Entry) -> (u8, u8) {
        match self {
            Self::OpenTargetsFirst => (
                match (tier, &entry.action) {
                    (0..=3, Action::FocusWindow(_) | Action::FocusAliasedWindow(_)) => 0,
                    (0..=3, Action::FocusBrowserTab(_)) => 1,
                    _ => 2,
                },
                0,
            ),
            Self::BestMatchFirst => (0, 0),
            Self::Custom(priorities) => match tier {
                0 => (0, 0),
                1..=3 => {
                    let source = if entry.azure.is_some() {
                        SearchSource::AzureDevOps
                    } else {
                        match &entry.action {
                            Action::FocusWindow(_) | Action::FocusAliasedWindow(_) => {
                                SearchSource::Windows
                            }
                            Action::FocusBrowserTab(_) => SearchSource::Tabs,
                            Action::OpenFolder(_) => SearchSource::Folders,
                            Action::OpenWithDefaultHandler => SearchSource::Files,
                            Action::OpenUrl(_) => SearchSource::Bookmarks,
                            Action::LaunchApp => SearchSource::Apps,
                            Action::OpenSettings
                            | Action::OpenHelp
                            | Action::OpenBookmarkEditor => SearchSource::Commands,
                            Action::OpenWindowsSetting => SearchSource::WindowsSettings,
                            _ => SearchSource::Unknown,
                        }
                    };
                    (
                        1,
                        priorities.get(source as usize).copied().unwrap_or(u8::MAX),
                    )
                }
                _ => (2, 0),
            },
        }
    }
}

#[cfg(test)]
pub(crate) fn search_entries<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
    search_order: SearchOrder,
) -> Vec<&'a Entry> {
    rank_unindexed(entries, query, search_paths, ranking, search_order)
        .into_iter()
        .map(|(_, entry)| entry)
        .collect()
}

/// 名前だけで照合する候補 (組み込みコマンド) や別名キーワードで照合する候補
/// (Windows 設定) は、`Entry` 単体から `Index::search` と同じ検索キーを再構築
/// できないため、差分絞り込みの対象外にする。
fn uses_special_search_keys(entry: &Entry) -> bool {
    matches!(
        entry.action,
        Action::OpenSettings
            | Action::OpenHelp
            | Action::OpenBookmarkEditor
            | Action::OpenWindowsSetting
    )
}

/// 前回の結果には元の索引順が無いので、同点の場合は索引から検索し直す。
pub(crate) fn try_refine_entries<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
    search_order: SearchOrder,
) -> Option<Vec<&'a Entry>> {
    let entries: Vec<&'a Entry> = entries.into_iter().collect();
    if entries.iter().any(|entry| uses_special_search_keys(entry)) {
        return None;
    }
    let ranked = rank_unindexed(entries, query, search_paths, ranking, search_order);
    if ranked.windows(2).any(|pair| (pair[0].0).0 == (pair[1].0).0) {
        return None;
    }
    Some(ranked.into_iter().map(|(_, entry)| entry).collect())
}

fn rank_unindexed<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
    search_order: SearchOrder,
) -> Vec<RankedMatch<'a>> {
    let terms = lower_terms(query);
    sort_matches(
        entries
            .into_iter()
            .enumerate()
            .filter_map(|(order, entry)| {
                // ranking.rank も path の小文字化を要求するため、search_paths に
                // 関わらず 1 回だけ計算して使い回す (rank 側で to_lowercase を
                // やり直すと、事前計算キャッシュを通らないこの経路のコストが
                // さらに増えてしまう)。
                let keys = LowerKeys::new(entry);
                score_entry(
                    entry,
                    Fields::from_keys(&keys, search_paths),
                    &terms,
                    ranking,
                    Fuzzy::Include,
                )
                .map(|score| (score, order, entry))
            }),
        if terms.is_empty() {
            SearchOrder::BestMatchFirst
        } else {
            search_order
        },
    )
}

/// `LowerKeys` で事前計算済みの候補群を検索する。`entries` と `lower_keys`
/// は同じ順序・同じ長さである前提 (`Index::build` が対で作る)。長さが
/// 合わない場合 (テストで `Index` を直接組み立て、キャッシュだけ未構築で
/// 残した場合など) は安全側に倒し、都度計算の `search_entries` へ回す。
pub(crate) fn search_entries_cached<'a>(
    entries: &'a [Entry],
    lower_keys: &[LowerKeys],
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
) -> Vec<&'a Entry> {
    search_entries_cached_multi(
        &[(entries, lower_keys)],
        std::iter::empty(),
        query,
        search_paths,
        ranking,
        SearchOrder::BestMatchFirst,
    )
}

/// 複数の候補群 (`entries` と対応する `lower_keys` の組) を横断して検索する。
/// 無接頭辞の通常検索が Folders / Open Windows / Bookmarks / Apps を
/// 一括で検索する経路向け。組ごとに `entries.len() != lower_keys.len()`
/// なら都度計算にフォールバックする (`search_entries_cached` と同じ規約)。
/// `paired_entries` は候補とキーを一緒に保持する索引から借用する。
/// `order` はソースをまたいで通し番号にし、ソース内の元の並びと
/// ソースの列挙順を同点時の並び順として保つ。
pub(crate) fn search_entries_cached_multi<'a>(
    sources: &[(&'a [Entry], &[LowerKeys])],
    paired_entries: impl Iterator<Item = (&'a Entry, &'a LowerKeys)> + Clone,
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
    search_order: SearchOrder,
) -> Vec<&'a Entry> {
    let terms = lower_terms(query);
    // fuzzy (tier6〜8) は Skim の DP で、候補文字列ぶんの `Vec<char>` 確保を
    // 伴う。実測で候補 2000 件に対し 2.3ms と、安価なティア (0〜5) の判定
    // (0.4ms) の 5 倍以上かかる。
    //
    // 一方でソートキーの第一要素は tier なので、tier5 以下で表示ぶん
    // (`FUZZY_SKIP_THRESHOLD`) が埋まれば fuzzy の結果は一覧に載り得ない。
    // そこで 1 巡目は fuzzy を飛ばし、埋まったらそのまま返す。埋まらなければ
    // fuzzy 込みで組み直す。
    //
    // 組み直しでは tier0〜5 の判定をやり直すことになる。外れた候補だけを
    // 控えて 2 巡目へ回す形も試したが、控えるための `Vec` のコストが
    // 再判定の節約を上回り速くならなかった (実測: `zzqqxx` でどちらも
    // 約 1.18ms)。単純な方を採る。
    let mut scored = scan_sources(
        sources,
        paired_entries.clone(),
        &terms,
        search_paths,
        ranking,
        Fuzzy::Skip,
    );
    if scored.len() < FUZZY_SKIP_THRESHOLD {
        scored = scan_sources(
            sources,
            paired_entries,
            &terms,
            search_paths,
            ranking,
            Fuzzy::Include,
        );
    }
    let search_order = if terms.is_empty() {
        SearchOrder::BestMatchFirst
    } else {
        search_order
    };
    rank_matches(scored.into_iter(), search_order)
}

/// `sources` を順に走査してスコア付きの一致を集める。`order` はソースを
/// またいで通し番号にし、ソース内の元の並びとソースの列挙順を同点時の
/// 並び順として保つ。
fn scan_sources<'a>(
    sources: &[(&'a [Entry], &[LowerKeys])],
    paired_entries: impl Iterator<Item = (&'a Entry, &'a LowerKeys)>,
    terms: &[String],
    search_paths: bool,
    ranking: &Ranking,
    fuzzy: Fuzzy,
) -> Vec<ScoredMatch<'a>> {
    let mut scored = Vec::new();
    let mut order = 0usize;
    let mut score = |entry: &'a Entry, keys: &LowerKeys| {
        if let Some(score) = score_entry(
            entry,
            Fields::from_keys(keys, search_paths),
            terms,
            ranking,
            fuzzy,
        ) {
            scored.push((score, order, entry));
        }
        order += 1;
    };
    for &(entries, lower_keys) in sources {
        // `entries.len() != lower_keys.len()` のときは都度計算にフォールバック
        // する (`search_entries_cached` と同じ規約)。
        let cached = entries.len() == lower_keys.len();
        for (position, entry) in entries.iter().enumerate() {
            let owned;
            let keys = if cached {
                &lower_keys[position]
            } else {
                owned = LowerKeys::new(entry);
                &owned
            };
            score(entry, keys);
        }
    }
    for (entry, keys) in paired_entries {
        score(entry, keys);
    }
    scored
}

pub(super) fn lower_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// 全語をスコアリングし、複数語のときは一番弱い一致を順位に使う。
///
/// `path_lower` はマッチ対象 (`path`、`search_paths` が false なら None) とは
/// 別に常に渡す。使用履歴の順位付け (`ranking.rank_lower`) がパスの小文字化を
/// 要求するため、`path` が None のときも呼び出し側の事前計算済み値を使い回し、
/// ここで `entry.path.to_lowercase()` を再計算しないようにする。
pub(super) fn score_entry(
    entry: &Entry,
    fields: Fields<'_>,
    terms: &[String],
    ranking: &Ranking,
    fuzzy: Fuzzy,
) -> Option<Score> {
    let Fields {
        name,
        breadcrumb,
        path,
        path_lower,
    } = fields;
    // 中間 Vec を作らず、全語一致を要求しつつ一番弱い一致へ畳み込む
    // (`Option<Vec<_>>` の collect は語ごとに match_score を呼ぶのは同じだが、
    // クエリのたびに毎候補でヒープ確保が走っていた。単語 1 個の検索が
    // 最頻出のため、そのケースの割り当てを消す効果が大きい)。
    let mut result: Option<(u8, i64)> = None;
    for term in terms {
        let score = match fuzzy {
            Fuzzy::Include => match_score(name, breadcrumb, path, term)?,
            Fuzzy::Skip => match_score_cheap(name, breadcrumb, path, term)?,
            Fuzzy::NameOnly => match_score_cheap(name, breadcrumb, path, term)
                .or_else(|| match_score(name, "", None, term))?,
        };
        result = Some(match result {
            Some(acc) => std::cmp::max_by_key(acc, score, |(tier, fuzzy_score)| {
                (*tier, Reverse(*fuzzy_score))
            }),
            None => score,
        });
    }
    let (tier, fuzzy_score) = result.unwrap_or((0, 0));
    Some((
        tier,
        ranking.pick_rank(entry, path_lower),
        fuzzy_score,
        ranking.rank_lower(entry, path_lower),
    ))
}

/// 文字列一致の質を最優先し、同点内では今の入力で選んだ回数 (FR-9.5.4)、
/// 使用頻度・最近使った順で並べる。
fn rank_matches<'a>(
    scored: impl Iterator<Item = ScoredMatch<'a>>,
    search_order: SearchOrder,
) -> Vec<&'a Entry> {
    sort_matches(scored, search_order)
        .into_iter()
        .map(|(_, entry)| entry)
        .collect()
}

fn sort_matches<'a>(
    scored: impl Iterator<Item = ScoredMatch<'a>>,
    search_order: SearchOrder,
) -> Vec<RankedMatch<'a>> {
    let mut matches: Vec<_> = scored
        .map(|((tier, picks, fuzzy_score, usage), order, entry)| {
            let priority = search_order.priority(tier, entry);
            (
                ((priority, tier, picks, Reverse(fuzzy_score), usage), order),
                entry,
            )
        })
        .collect();
    matches.sort_by_key(|(key, _)| *key);
    matches
}

/// 同じパスを指す項目 (config の Folder / Recent Folders / Frequent
/// Folders など、出所違いで同一フォルダが複数登録され得る) を 1 件へ
/// たたむ。先に追加された方を残すので、config.items を優先し
/// Recent > Frequent の順にフォールバックする (呼び出し側の追加順)。
pub(crate) fn dedup_by_path(entries: Vec<Entry>) -> Vec<Entry> {
    let mut seen = std::collections::HashSet::new();
    entries
        .into_iter()
        .filter(|entry| {
            if entry.path.is_empty() {
                return true;
            }
            seen.insert(path_dedup_key(&entry.path))
        })
        .collect()
}

/// ローカルパスの重複判定キー。区切り文字を `\` に揃え、ルート以外の末尾 `\` を落とす。
/// URL (`://` を含むもの) はスキームとホストだけを小文字化し、パス以降の大小は保つ。
fn path_dedup_key(path: &str) -> String {
    if let Some(url_key) = super::normalize_url_key(path.trim_start()) {
        return url_key;
    }
    let normalized = path.replace('/', "\\").to_lowercase();
    let trimmed = normalized.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.ends_with(':') && normalized.len() > 2 {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        normalized
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
pub(crate) fn bench_score_cheap(
    entry: &Entry,
    keys: &LowerKeys,
    search_paths: bool,
    terms: &[String],
    ranking: &Ranking,
) -> Option<Score> {
    score_entry(
        entry,
        Fields::from_keys(keys, search_paths),
        terms,
        ranking,
        Fuzzy::Skip,
    )
}

#[cfg(test)]
pub(crate) fn bench_cached_multi<'a>(
    sources: &[(&'a [Entry], &[LowerKeys])],
    query: &str,
    search_paths: bool,
    ranking: &Ranking,
) -> Vec<&'a Entry> {
    search_entries_cached_multi(
        sources,
        std::iter::empty(),
        query,
        search_paths,
        ranking,
        SearchOrder::BestMatchFirst,
    )
}

#[cfg(test)]
pub(crate) fn fuzzy_skip_threshold() -> usize {
    FUZZY_SKIP_THRESHOLD
}

#[cfg(test)]
pub(crate) fn bench_dedup(entries: Vec<Entry>) -> Vec<Entry> {
    dedup_by_path(entries)
}

#[cfg(test)]
pub(crate) fn keys_path(keys: &LowerKeys) -> &str {
    &keys.path
}
