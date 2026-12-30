//! 検索語ごとの学習 (FR-9.5.4) の対象になる入力を決める。

use super::{
    APPS_PREFIX, BOOKMARK_PREFIX, EDITOR_PREFIX, HISTORY_PREFIX, TERMINAL_PREFIX,
    WINDOWS_SETTINGS_PREFIX, effective_search_term, normalize_path_input, prefix_badge,
};

/// 学習するプレフィックス。使用履歴で並べ、かつ選択を履歴に記録するものだけ。
const LEARNED_PREFIXES: [&str; 6] = [
    BOOKMARK_PREFIX,
    HISTORY_PREFIX,
    APPS_PREFIX,
    TERMINAL_PREFIX,
    EDITOR_PREFIX,
    WINDOWS_SETTINGS_PREFIX,
];

/// これより短い検索語は候補を絞れておらず、選んだ候補との結び付きが弱い。
const MIN_TERM_CHARS: usize = 2;

/// 学習に使う入力なら、大文字小文字と空白の差を除いたキー
/// (`"{プレフィックス}:{検索語}"`、通常検索ではプレフィックスが空) を返す。
///
/// 記録と検索の両方がこのキーを使う。プレフィックスの判定は大文字小文字と
/// 行頭の空白を区別するので、検索語とは別に持たないと、通常検索の `B foo` が
/// ブックマーク検索の `b foo` と同じキーになる。
pub(crate) fn learnable_query(query: &str) -> Option<String> {
    let prefix = LEARNED_PREFIXES
        .iter()
        .find(|prefix| query.starts_with(**prefix));
    if prefix.is_none() && (prefix_badge(query).is_some() || normalize_path_input(query).is_some())
    {
        return None;
    }
    let term = effective_search_term(query);
    if term.trim().chars().count() < MIN_TERM_CHARS {
        return None;
    }
    let words: Vec<String> = term.split_whitespace().map(str::to_lowercase).collect();
    let scope = prefix.map_or("", |prefix| prefix.trim_end());
    Some(format!("{scope}:{}", words.join(" ")))
}
