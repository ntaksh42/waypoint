use super::super::*;
use super::fixture::index;
use crate::config::ListSection;

fn labels(index: &Index) -> Vec<&'static str> {
    index.sections().iter().map(|(label, _)| *label).collect()
}

/// 設定の並びがそのまま表示順になり、含まれない区分は出さない。
#[test]
fn sections_follow_the_configured_order_and_hide_omitted_ones() {
    let mut index = index();
    index.list_sections = vec![ListSection::Apps, ListSection::Folders];
    assert_eq!(labels(&index), ["Apps", "Folders"]);
}

/// Recent は Quick Launch で選んだ候補だけを、最後に選んだのが新しい順に出す。
#[test]
fn recent_lists_selected_entries_newest_first() {
    let mut index = index();
    let older = index.entries[0].clone();
    let newer = index.apps[0].clone();
    index.ranking = index
        .ranking
        .clone()
        .with_selection(&older, 9, 100)
        .with_selection(&newer, 1, 200);
    let sections = index.sections();
    let (label, recent) = &sections[0];
    assert_eq!(*label, "Recent");
    assert_eq!(
        recent.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        [newer.name.as_str(), older.name.as_str()]
    );
}

/// 履歴が無ければ Recent 区分は出さない。
#[test]
fn recent_is_skipped_without_history() {
    assert!(!labels(&index()).contains(&"Recent"));
}

/// Recent は `key_for` 基準で重複排除するため、URL の大小文字違いは別候補として残り、
/// 同じ URL の別タイトルは 1 件に畳まれる。同じフォルダの別名も 1 件に畳まれる。
#[test]
fn recent_deduplicates_by_history_key_preserving_url_case() {
    let mut index = index();
    index.bookmarks = vec![
        Entry {
            azure: None,
            name: "Upper".into(),
            breadcrumb: String::new(),
            path: "https://example.com/Repo".into(),
            action: Action::OpenUrl("https://example.com/Repo".into()),
            branch: None,
        },
        Entry {
            azure: None,
            name: "Lower".into(),
            breadcrumb: String::new(),
            path: "https://example.com/repo".into(),
            action: Action::OpenUrl("https://example.com/repo".into()),
            branch: None,
        },
    ];
    index.bookmarks_lower = search::LowerKeys::build_for(&index.bookmarks);
    index.history = vec![Entry {
        azure: None,
        name: "Lower (from history)".into(),
        breadcrumb: String::new(),
        path: "https://example.com/repo".into(),
        action: Action::OpenUrl("https://example.com/repo".into()),
        branch: None,
    }];
    index.history_lower = search::LowerKeys::build_for(&index.history);
    let duplicate_folder = Entry {
        azure: None,
        name: "Renamed Release".into(),
        breadcrumb: "Recent Folders".into(),
        path: index.entries[0].path.to_lowercase(),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    };
    index.entries.push(duplicate_folder);
    index.entries_lower = search::LowerKeys::build_for(&index.entries);
    index.ranking = index
        .ranking
        .clone()
        .with_selection(&index.bookmarks[0], 1, 300)
        .with_selection(&index.bookmarks[1], 1, 250)
        .with_selection(&index.history[0], 1, 240)
        .with_selection(&index.entries[0], 1, 200);
    let recent = &index.sections()[0].1;
    assert_eq!(
        recent.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Upper", "Lower", "Release"]
    );
}

#[test]
fn recent_includes_terminal_editor_and_enabled_windows_settings() {
    let mut index = index();
    index.windows_settings = true;
    let terminal = index.terminal_folders[0].clone();
    let editor = index.editor_folders[0].clone();
    let setting = windows_setting_entries().0[0].clone();
    index.ranking = index
        .ranking
        .clone()
        .with_selection(&terminal, 1, 300)
        .with_selection(&editor, 1, 200)
        .with_selection(&setting, 1, 100);
    let recent = &index.sections()[0].1;
    assert_eq!(
        recent.iter().map(|e| e.action.clone()).collect::<Vec<_>>(),
        [
            terminal.action.clone(),
            editor.action.clone(),
            setting.action.clone()
        ]
    );
}
