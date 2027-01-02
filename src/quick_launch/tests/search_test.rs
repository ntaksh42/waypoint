use super::super::*;
use super::fixture::{config_without_live_scans, index};
use crate::config::Config;
use crate::dynamic::Menus;

#[test]
fn all_terms_must_match_name_or_breadcrumb() {
    let index = index();
    let found = index.search("way rel");
    assert_eq!(
        found
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["Release"]
    );
}

#[test]
fn exact_and_prefix_matches_rank_before_substrings() {
    let index = index();
    let found = index.search("waypoint");
    // FR-9.2: 無接頭辞の通常検索は Folders / Open Windows / Bookmarks /
    // Apps を横断する (History は対象外、`h ` プレフィックス限定)。
    // タイトルに一致したウィンドウを先に出し、残りは一致度順に並べる。
    assert_eq!(
        found
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        [
            "waypoint - Notepad",
            "Waypoint docs",
            "Old waypoint",
            "Release"
        ]
    );
}

#[test]
fn normal_search_prioritizes_title_matches_for_windows_then_tabs() {
    let mut index = Index {
        bookmarks: vec![Entry {
            name: "Outlook".into(),
            ..index().bookmarks.remove(0)
        }],
        windows: vec![
            Entry {
                name: "Mail - Outlook".into(),
                ..index().windows.remove(0)
            },
            Entry {
                name: "Output log".into(),
                action: Action::FocusWindow(2),
                ..index().windows.remove(0)
            },
        ],
        ..Index::default()
    };
    index.set_browser_tabs(&[(
        crate::browser_tabs::Browser::Chrome,
        crate::browser_tabs::Tab {
            id: 7,
            window_id: 3,
            title: "Outlook web".into(),
            url: "https://example.test/outlook".into(),
            source: None,
        },
    )]);
    let previous: Vec<_> = index.search("out").into_iter().cloned().collect();
    let expected = ["Mail - Outlook", "Outlook web", "Outlook", "Output log"];
    for results in [
        index.search("outl"),
        search_entries(&previous, "outl", false, &index.ranking, index.search_order),
    ] {
        assert_eq!(
            results
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn previously_selected_entry_ranks_before_same_score_siblings() {
    // 両方とも prefix 一致で同スコアになる 2 件。並び順 (order) だけなら
    // Alpha が先に出るはずだが、Beta の選択履歴があれば逆転する
    let alpha = Entry {
        azure: None,
        name: "Alpha Tools".into(),
        breadcrumb: String::new(),
        path: r"C:\Alpha".into(),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    };
    let beta = Entry {
        azure: None,
        name: "Alpha Utils".into(),
        breadcrumb: String::new(),
        path: r"C:\Beta".into(),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    };
    let mut idx = Index {
        entries: vec![alpha, beta.clone()],
        ..Index::default()
    };
    idx.ranking = Ranking::default().with_selection(&beta, 3, 100);

    let found = idx.search("alpha");
    assert_eq!(
        found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Alpha Utils", "Alpha Tools"]
    );
}

#[test]
fn path_search_is_opt_in() {
    let mut index = index();
    assert!(index.search("target").is_empty());
    index.search_paths = true;
    assert_eq!(index.search("target")[0].name, "Release");
}

#[test]
fn window_prefix_switches_to_window_only_search() {
    let index = index();
    let found = index.search("w notepad");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::FocusWindow(12345));
}

/// FR-9.2: `w ` プレフィックスなしでも Open Windows は通常検索の対象。
#[test]
fn open_windows_are_searched_without_the_window_prefix() {
    let index = index();
    let found = index.search("notepad");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::FocusWindow(12345));
}

/// FR-9.15.1: `ps ` プレフィックスはフォルダ候補だけに絞り込み、
/// 選択時のアクションを `OpenInTerminal` に差し替える。
#[test]
fn terminal_prefix_switches_to_folder_only_search_with_terminal_action() {
    let index = index();
    let found = index.search("ps waypoint docs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::OpenInTerminal);
    assert_eq!(found[0].path, r"E:\waypoint\docs");
}

/// FR-9.15.5: `cx ` はフォルダ候補だけに絞り込み、選択時のアクションを
/// `OpenCodex` に差し替える。`cc ` と違い検索欄の補完は挟まない。
#[test]
fn codex_prefix_switches_to_folder_only_search_with_codex_action() {
    let index = index();
    let found = index.search("cx waypoint docs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::OpenCodex);
    assert_eq!(found[0].path, r"E:\waypoint\docs");
    assert!(index.search("cx github").is_empty());
}

/// `ps ` はブックマークやウィンドウなど、フォルダ以外の候補を含まない。
#[test]
fn terminal_prefix_excludes_non_folder_candidates() {
    let index = index();
    let found = index.search("ps github");
    assert!(found.is_empty());
}

/// `ed ` はフォルダだけを設定済みエディターで開く候補へ差し替える。
#[test]
fn editor_prefix_switches_to_folder_only_search_with_editor_action() {
    let index = index();
    let found = index.search("ed waypoint docs");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::OpenInEditor("code".into()));
    assert_eq!(found[0].path, r"E:\waypoint\docs");
}

#[test]
fn editor_prefix_uses_the_configured_command() {
    let mut config = config_without_live_scans();
    config.settings.quick_launch.editor_command = "idea64.exe".into();
    config.items = vec![crate::config::Item::Folder {
        name: "Waypoint".into(),
        path: r"E:\waypoint".into(),
        open: None,
        icon: None,
        show_branch: false,
    }];
    let index = Index::build(&config, &Menus::default());

    let found = index.search("ed waypoint");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::OpenInEditor("idea64.exe".into()));
}

#[test]
fn editor_prefix_excludes_non_folder_candidates() {
    let index = index();
    assert!(index.search("ed github").is_empty());
}

/// FR-9.15.4: `cc ` はセッション名の入力に入るまでフォルダ候補だけに
/// 絞り込み、選択時のアクションは検索欄を補完する `ReplaceQuery` にする。
#[test]
fn claude_code_prefix_switches_to_folder_only_search_with_replace_query_action() {
    let index = index();
    let found = index.search("cc waypoint docs");
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].action,
        Action::ReplaceQuery(r"cc E:\waypoint\docs ".into())
    );
    assert_eq!(found[0].path, r"E:\waypoint\docs");
}

/// `cc ` はブックマークやウィンドウなど、フォルダ以外の候補を含まない。
#[test]
fn claude_code_prefix_excludes_non_folder_candidates() {
    let index = index();
    assert!(index.search("cc github").is_empty());
}

/// フォルダ選択で確定した `<folder> ` が先頭に来たら、フォルダ絞り込みでは
/// なく確定候補 1 件の組み立てへ切り替わる (`claude_code_entry` が担当する
/// ため `Index::search` 自体は何も返さない)。
#[test]
fn claude_code_prefix_stops_narrowing_folders_once_session_name_starts() {
    let index = index();
    assert!(index.search(r"cc E:\waypoint\docs review").is_empty());
}

/// タイトルにアプリ名が出ないウィンドウも、所有プロセス名で
/// 見つけられる (`w chrome` のような検索)。
#[test]
fn window_search_also_matches_the_owning_process_name() {
    use crate::dynamic::WindowEntry;

    let dynamic = Menus {
        all_windows: vec![WindowEntry {
            title: "新しいタブ".to_string(),
            hwnd: 999,
            process_name: "chrome.exe".to_string(),
        }],
        ..Menus::default()
    };
    let index = Index::build(&Config::default(), &dynamic);
    let found = index.search("w chrome");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::FocusWindow(999));
}

/// トレイの "Current Windows" 表示は件数を絞るが (ITEM_LIMIT) 、
/// Quick Launch の検索索引は絞られていない全件から作られること。
/// 絞られた current_windows だけを索引に使うと、開いているウィンドウが
/// 多い環境で一部が `w ` 検索に一切ヒットしなくなる (実際の不具合)。
#[test]
fn window_search_uses_all_windows_not_the_truncated_tray_list() {
    use crate::dynamic::WindowEntry;

    let window = |hwnd: isize| WindowEntry {
        title: format!("Window {hwnd}"),
        hwnd,
        process_name: "app.exe".to_string(),
    };

    let dynamic = Menus {
        // トレイ表示用は 1 件だけに絞られているとする
        current_windows: vec![window(1)],
        // 検索索引用は絞られていない全件
        all_windows: vec![window(1), window(2), window(3)],
        ..Menus::default()
    };
    let index = Index::build(&Config::default(), &dynamic);
    let found = index.search("w window");
    assert_eq!(found.len(), 3);
}

/// `Ctrl+W` で閉じたウィンドウ (FR-9.8.5) は、指定した 1 件だけが `w ` 検索から消え、
/// 残りの候補と並列キー (`windows_lower`) の対応がずれないこと。
#[test]
fn remove_window_drops_only_the_closed_window() {
    use crate::dynamic::WindowEntry;

    let window = |hwnd: isize| WindowEntry {
        title: format!("Window {hwnd}"),
        hwnd,
        process_name: "app.exe".to_string(),
    };
    let dynamic = Menus {
        all_windows: vec![window(1), window(2), window(3)],
        ..Menus::default()
    };
    let mut index = Index::build(&Config::default(), &dynamic);

    index.remove_window(2);

    let found = index.search("w window");
    assert_eq!(found.len(), 2);
    assert!(index.search("w window 2").is_empty());
    assert_eq!(index.windows.len(), index.windows_lower.len());
    // 存在しない hwnd は何も変えない
    index.remove_window(99);
    assert_eq!(index.search("w window").len(), 2);
}

#[test]
fn apps_prefix_switches_to_apps_only_search() {
    let index = index();
    let found = index.search("a code");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::LaunchApp);
}

#[test]
fn tabs_prefix_searches_the_live_tab_cache_only() {
    let mut index = index();
    index.set_browser_tabs(&[(
        crate::browser_tabs::Browser::Chrome,
        crate::browser_tabs::Tab {
            id: 7,
            window_id: 3,
            title: "Waypoint documentation".into(),
            url: "https://example.test/waypoint".into(),
            source: None,
        },
    )]);

    let found = index.search("t example.test");
    assert_eq!(found.len(), 1);
    assert!(matches!(
        found[0].action,
        Action::FocusBrowserTab(crate::browser_tabs::TabTarget {
            browser: crate::browser_tabs::Browser::Chrome,
            tab_id: 7,
            window_id: 3,
            ..
        })
    ));
    assert_eq!(found[0].path, "https://example.test/waypoint");
    let normal = index.search("waypoint documentation");
    assert_eq!(normal[0].action, found[0].action);
}

/// FR-9.17.1: タブを 1 件も受け取っていなければ、検索語に関係なく導入案内だけを出す。
#[test]
fn tabs_prefix_offers_the_setup_guide_until_a_snapshot_arrives() {
    let index = index();
    for query in ["t ", "t example"] {
        let found = index.search(query);
        assert_eq!(found.len(), 1, "{query}");
        assert_eq!(found[0].action, Action::OpenTabSetupGuide);
        assert!(found[0].to_item().is_none());
    }
}

/// FR-9.2: `a ` プレフィックスなしでもアプリは通常検索の対象。
#[test]
fn apps_are_searched_without_the_apps_prefix() {
    let index = index();
    let found = index.search("code");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].action, Action::LaunchApp);
}

/// 絞り込みなしの一覧は、データを持つ区分だけを由来別に分けて返す。
/// フィクスチャの `index()` は Azure DevOps も持つが、区分見出し
/// 一覧には含めない (プレフィックス検索でしか出さない設計)。
#[test]
fn sections_group_results_by_source_and_skip_empty_ones() {
    let index = index();
    let sections = index.sections();
    assert_eq!(
        sections.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        ["Folders", "Open Windows", "Bookmarks", "History", "Apps"]
    );
    let folders = &sections
        .iter()
        .find(|(label, _)| *label == "Folders")
        .unwrap()
        .1;
    assert_eq!(folders.len(), 3);
}

/// 区分ごとの件数を絞る (一覧が縦に伸びすぎないようにするため)。
#[test]
fn sections_cap_each_source_at_the_section_limit() {
    let mut index = index();
    index.entries = (0..10)
        .map(|n| Entry {
            azure: None,
            name: format!("Folder {n}"),
            breadcrumb: String::new(),
            path: format!(r"C:\folder{n}"),
            action: Action::OpenFolder(OpenMode::NewWindow),
            branch: None,
        })
        .collect();

    let sections = index.sections();
    let folders = &sections
        .iter()
        .find(|(label, _)| *label == "Folders")
        .unwrap()
        .1;
    assert_eq!(folders.len(), 6);
}

#[test]
fn bookmark_prefix_switches_to_bookmark_only_search() {
    let index = index();
    let found = index.search("b git");
    assert_eq!(
        found
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["GitHub"]
    );
    assert_eq!(
        found[0].action,
        Action::OpenUrl("https://github.com/".into())
    );
}

/// FR-9.2: `b ` プレフィックスなしでもブックマークは通常検索の対象。
#[test]
fn bookmarks_are_searched_without_the_bookmark_prefix() {
    let index = index();
    let found = index.search("github");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "GitHub");
}

#[test]
fn bookmark_search_matches_the_url_too() {
    let index = index();
    let found = index.search("b example.com");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Example");
}

#[test]
fn history_prefix_switches_to_history_only_search() {
    let index = index();
    let found = index.search("h github.com/example");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "WayPoint pull request");
}

/// ブラウザ履歴は件数が多く、通常検索に含めるとキー入力ごとの全件走査が
/// 重くなるため対象外 (`h ` プレフィックス限定)。
#[test]
fn without_the_history_prefix_history_is_not_searched() {
    let index = index();
    assert!(index.search("pull request").is_empty());
}

#[test]
fn shell_items_are_indexed_and_open_with_default_handler() {
    let config = Config {
        items: vec![Item::Shell {
            name: "This PC".to_string(),
            target: "shell:MyComputerFolder".to_string(),
        }],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let found = index.search("this pc");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "shell:MyComputerFolder");
    assert_eq!(found[0].action, Action::OpenWithDefaultHandler);
}

#[test]
fn file_items_are_indexed_and_open_with_default_handler() {
    let config = Config {
        items: vec![Item::File {
            name: "Notes".to_string(),
            path: r"E:\notes.txt".to_string(),
            icon: None,
        }],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let found = index.search("notes");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, r"E:\notes.txt");
    assert_eq!(found[0].action, Action::OpenWithDefaultHandler);
}

#[test]
fn same_path_from_config_and_recent_and_frequent_folds_into_one() {
    use crate::dynamic::PathEntry;

    let config = Config {
        items: vec![Item::Folder {
            name: "DevDeck".to_string(),
            path: r"E:\DevDeck".to_string(),
            open: None,
            icon: None,
            show_branch: false,
        }],
        ..config_without_live_scans()
    };
    let dynamic = Menus {
        recent_folders: vec![PathEntry {
            name: "DevDeck".to_string(),
            path: r"E:\DevDeck".to_string(),
        }],
        frequent_folders: vec![PathEntry {
            name: "DevDeck".to_string(),
            path: r"e:\devdeck".to_string(), // 大文字小文字違いでも同一視する
        }],
        ..Menus::default()
    };
    let index = Index::build(&config, &dynamic);
    let found = index.search("devdeck");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].breadcrumb, ""); // config.items 直下 = breadcrumb なし
}

#[test]
fn dedup_by_path_normalizes_slashes_and_trailing_backslashes() {
    let folder = |name: &str, path: &str| Entry {
        azure: None,
        name: name.into(),
        breadcrumb: String::new(),
        path: path.into(),
        action: Action::OpenFolder(OpenMode::NewWindow),
        branch: None,
    };
    let deduped = rank::dedup_by_path(vec![
        folder("First", r"E:\waypoint\docs"),
        folder("Slash", "E:/waypoint/docs/"),
        folder("Root1", r"C:\"),
        folder("Root2", "C:/"),
        folder("DriveOnly", "C:"),
        folder("Unc1", r"\\server\share\"),
        folder("Unc2", r"//server/share"),
    ]);
    assert_eq!(
        deduped.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["First", "Root1", "DriveOnly", "Unc1"]
    );
}
