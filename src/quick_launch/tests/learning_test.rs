//! 検索語ごとの学習 (FR-9.5.4)。

use super::super::*;
use crate::config::OpenMode;
use crate::quick_launch_history::Ranking;

fn folder(name: &str) -> Entry {
    Entry {
        azure: None,
        name: name.into(),
        breadcrumb: String::new(),
        path: format!(r"C:\{name}"),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    }
}

fn index(names: &[&str], ranking: Ranking) -> Index {
    Index {
        entries: names.iter().map(|name| folder(name)).collect(),
        ranking,
        ..Index::default()
    }
}

fn names(entries: Vec<&Entry>) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

#[test]
fn picks_for_the_same_query_outrank_total_usage() {
    let ranking = Ranking::default()
        .with_selection(&folder("docs"), 30, 100)
        .with_pick("doc", &folder("Docker"), 3);
    let index = index(&["docs", "Docker"], ranking);
    assert_eq!(names(index.search("doc")), ["Docker", "docs"]);
    assert_eq!(names(index.search(" DOC ")), ["Docker", "docs"]);
    // 別の検索語には影響しない (`do` は固定の候補にも一致するので先頭だけ見る)
    assert_eq!(names(index.search("do"))[..2], ["docs", "Docker"]);
}

#[test]
fn picks_do_not_outrank_a_better_match() {
    let ranking = Ranking::default().with_pick("doc", &folder("My doc"), 9);
    let index = index(&["My doc", "docs", "doc"], ranking);
    assert_eq!(names(index.search("doc")), ["doc", "docs", "My doc"]);
}

#[test]
fn picks_order_fuzzy_matches_before_their_score() {
    let entries = ["Visual Studio Code", "Vast Scenic Coast"];
    let before = names(index(&entries, Ranking::default()).search("vsc"))
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(before.len(), 2);
    let ranking = Ranking::default().with_pick("vsc", &folder(&before[1]), 1);
    assert_eq!(
        names(index(&entries, ranking).search("vsc")),
        [before[1].as_str(), before[0].as_str()]
    );
}

#[test]
fn refining_the_previous_results_uses_the_picks() {
    let ranking = Ranking::default()
        .with_selection(&folder("docs"), 30, 100)
        .with_pick("doc", &folder("Docker"), 3);
    let previous = [folder("docs"), folder("Docker")];
    let refined = try_refine_entries(
        &previous,
        "doc",
        false,
        &ranking.for_query("doc"),
        SearchOrder::BestMatchFirst,
    );
    assert_eq!(names(refined.unwrap()), ["Docker", "docs"]);
}

#[test]
fn try_refine_entries_skips_name_only_and_windows_setting_sources() {
    for action in [
        Action::OpenBookmarkEditor,
        Action::OpenSettings,
        Action::OpenHelp,
        Action::OpenWindowsSetting,
    ] {
        let entry = Entry {
            azure: None,
            name: "Edit Bookmarks".into(),
            breadcrumb: "Edit Edge bookmarks".into(),
            path: String::new(),
            action,
            branch: None,
        };
        assert!(
            try_refine_entries(
                &[entry],
                "edge",
                false,
                &Ranking::default(),
                SearchOrder::BestMatchFirst,
            )
            .is_none()
        );
    }
}

/// 設定ページの検索キーはパスを持たない。履歴はパスで引けること。
#[test]
fn picks_reorder_windows_settings() {
    let index = Index {
        windows_settings: true,
        ..Index::default()
    };
    let before: Vec<Entry> = index.search("ws set").into_iter().cloned().collect();
    // 一致の段が同じ候補を選ぶため、履歴だけで 1 行目に来るものを探す
    let reordered = before.iter().skip(1).any(|entry| {
        let index = Index {
            windows_settings: true,
            ranking: Ranking::default().with_pick("ws set", entry, 1),
            ..Index::default()
        };
        index.search("ws set")[0] == entry
    });
    assert!(reordered);
}

#[test]
fn only_queries_ranked_by_history_are_learned() {
    assert_eq!(learnable_query(" Foo  BAR "), Some(":foo bar".into()));
    assert_eq!(learnable_query("b Foo"), Some("b:foo".into()));
    // 大文字と行頭の空白はプレフィックスにならず、通常検索として扱う
    assert_eq!(learnable_query("B foo"), Some(":b foo".into()));
    assert_eq!(learnable_query(" b foo"), Some(":b foo".into()));
    for query in [
        "",
        "f",
        "b f",
        "f report",
        "az pr foo",
        "?? secret",
        "w note",
        "cc proj",
        r"C:\work",
        r"\\server\share",
    ] {
        assert_eq!(learnable_query(query), None, "{query}");
    }
}
