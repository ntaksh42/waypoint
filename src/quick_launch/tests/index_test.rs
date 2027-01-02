//! `Index::refresh_dynamic` — Recent/Frequent Folders と開いているウィンドウ
//! だけを差し替え、apps / bookmarks / history / azure* は保持することの検証。

use super::super::*;
use super::fixture::config_without_live_scans;
use crate::dynamic::{Menus, WindowEntry};

fn azure_candidate(kind: crate::azure_devops::Kind, name: &str) -> crate::azure_devops::Candidate {
    crate::azure_devops::Candidate {
        work_item_type: None,
        kind,
        status: if kind == crate::azure_devops::Kind::PullRequest {
            "active".into()
        } else {
            "New".into()
        },
        name: name.into(),
        detail: "Azure DevOps — org/project".into(),
        branch: None,
        url: format!("https://dev.azure.com/org/project/{name}"),
        organization: "org".into(),
        project: "project".into(),
        aliases: Vec::new(),
        priority: 0,
        is_mine: false,
        is_author: false,
        is_reviewer: false,
        needs_my_review: false,
        waiting_for_others: false,
        is_draft: false,
        ready_to_complete: false,
        is_stale: false,
    }
}

#[test]
fn refresh_dynamic_replaces_windows_but_keeps_apps_bookmarks_and_history() {
    let mut config = config_without_live_scans();
    // Windows の一覧は refresh_dynamic で更新される対象なので、
    // このテストでは検索できるように有効化する
    // (config_without_live_scans は実マシンをスキャンさせないため既定で無効)。
    config.settings.quick_launch.include_open_windows = true;
    let mut index = Index::build(&config, &Menus::default());

    // apps/bookmarks/history は実マシンをスキャンしないよう config で
    // 無効化しているので、ここでは保持されることを確認するためのダミー
    // データを直接差し込む (`fixture::index` と同じ手法)。
    index.apps = vec![Entry {
        azure: None,
        name: "Visual Studio Code".into(),
        breadcrumb: String::new(),
        path: r"C:\Start Menu\Visual Studio Code.lnk".into(),
        action: Action::LaunchApp,
        branch: None,
    }];
    index.apps_lower = search::LowerKeys::build_for(&index.apps);
    index.bookmarks = vec![Entry {
        azure: None,
        name: "GitHub".into(),
        breadcrumb: String::new(),
        path: "https://github.com/".into(),
        action: Action::OpenUrl("https://github.com/".into()),
        branch: None,
    }];
    index.bookmarks_lower = search::LowerKeys::build_for(&index.bookmarks);

    let dynamic = Menus {
        all_windows: vec![WindowEntry {
            title: "Notepad".to_string(),
            hwnd: 42,
            process_name: "notepad.exe".to_string(),
        }],
        ..Menus::default()
    };
    index.refresh_dynamic(&config, &dynamic);

    // 新しいウィンドウが検索できる
    let windows = index.search("w notepad");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].action, Action::FocusWindow(42));

    // apps/bookmarks は refresh_dynamic を経ても消えない (再スキャンしていない)
    assert_eq!(index.apps.len(), 1);
    assert_eq!(index.apps[0].name, "Visual Studio Code");
    assert_eq!(index.bookmarks.len(), 1);
    assert_eq!(index.bookmarks[0].name, "GitHub");
}

#[test]
fn refresh_dynamic_updates_recent_and_frequent_folders() {
    use crate::dynamic::PathEntry;

    let config = config_without_live_scans();
    let mut index = Index::build(&config, &Menus::default());

    let dynamic = Menus {
        recent_folders: vec![PathEntry {
            name: "Downloads".into(),
            path: r"C:\Users\me\Downloads".into(),
        }],
        ..Menus::default()
    };
    index.refresh_dynamic(&config, &dynamic);

    let found = index.search("downloads");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, r"C:\Users\me\Downloads");
}

/// `Index::refresh_azure_candidates` は Azure DevOps の候補だけを組み直し、
/// apps / bookmarks / history / Recent Folders は保持する。
///
/// バックグラウンド同期の完了通知はフル `Index::build` を呼ばない
/// (呼ぶとスタートメニューの再スキャンが同期のたびに UI スレッドで走る)。
/// その前提が崩れていないことを、再スキャンすると消えるダミーデータが
/// 残っているかで確かめる。
#[test]
fn refresh_azure_keeps_apps_bookmarks_history_and_folders() {
    use crate::dynamic::PathEntry;

    let mut config = config_without_live_scans();
    // Index 構築中は Azure を無効にして実際の API / SQLite を触らせない。
    config.settings.quick_launch.azure_devops.enabled = false;

    let dynamic = Menus {
        recent_folders: vec![PathEntry {
            name: "Downloads".into(),
            path: r"C:\Users\me\Downloads".into(),
        }],
        ..Menus::default()
    };
    let mut index = Index::build(&config, &dynamic);

    // 実マシンをスキャンしない設定なので、保持を確かめる対象を直接差し込む
    index.apps = vec![Entry {
        azure: None,
        name: "Visual Studio Code".into(),
        breadcrumb: String::new(),
        path: r"C:\Start Menu\Visual Studio Code.lnk".into(),
        action: Action::LaunchApp,
        branch: None,
    }];
    index.apps_lower = search::LowerKeys::build_for(&index.apps);
    index.bookmarks = vec![Entry {
        azure: None,
        name: "GitHub".into(),
        breadcrumb: String::new(),
        path: "https://github.com/".into(),
        action: Action::OpenUrl("https://github.com/".into()),
        branch: None,
    }];
    index.bookmarks_lower = search::LowerKeys::build_for(&index.bookmarks);
    index.history = vec![Entry {
        azure: None,
        name: "Rust docs".into(),
        breadcrumb: "Chrome History".into(),
        path: "https://doc.rust-lang.org/".into(),
        action: Action::OpenUrl("https://doc.rust-lang.org/".into()),
        branch: None,
    }];
    index.history_lower = search::LowerKeys::build_for(&index.history);

    // Azure を有効化せず、明示的な候補スナップショットだけで更新する。
    let groups = crate::azure_devops::CachedCandidateGroups {
        pull_requests: vec![azure_candidate(
            crate::azure_devops::Kind::PullRequest,
            "PR 7: Faster refresh",
        )],
        work_items: vec![azure_candidate(
            crate::azure_devops::Kind::WorkItem,
            "42: Remove UI I/O",
        )],
    };
    index.refresh_azure_candidates(&config.settings.quick_launch, groups.clone());
    index.azure_enabled = true;

    // 同じ候補の差し替えは「変化なし」になり、一覧を描き直さない
    let settings = &config.settings.quick_launch;
    let same = crate::quick_launch::build_azure(&settings.azure_devops, groups);
    assert!(!index.install_azure(settings, same));

    assert_eq!(index.apps.len(), 1, "apps が再スキャンされて消えている");
    assert_eq!(index.apps[0].name, "Visual Studio Code");
    assert_eq!(index.bookmarks.len(), 1, "bookmarks が消えている");
    assert_eq!(index.bookmarks[0].name, "GitHub");
    assert_eq!(index.history.len(), 1, "history が消えている");
    assert_eq!(index.history[0].name, "Rust docs");

    // Recent Folders (entries 側) も保持される
    let found = index.search("downloads");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, r"C:\Users\me\Downloads");

    // 検索経路からも引けること (lower キーが対で保たれている)
    assert_eq!(index.search("a visual").len(), 1);
    assert_eq!(index.search("b github").len(), 1);
    assert_eq!(index.search("h rust").len(), 1);
    assert_eq!(index.search("az faster refresh").len(), 1);
    assert_eq!(
        index
            .search_cached_work_items(Default::default(), "remove ui")
            .len(),
        1
    );

    let empty = crate::quick_launch::build_azure(&settings.azure_devops, Default::default());
    assert!(index.install_azure(settings, empty));
}

/// `Index::refresh_config_items` は config 由来の候補を組み直しつつ、
/// apps / bookmarks / history は保持する。
///
/// お気に入り登録 (`Ctrl+Shift+Enter`) の経路。新しく足した項目が
/// すぐ検索できること (これが目的) と、スタートメニューの再スキャンが
/// 起きていないこと (これが最適化) の両方を見る。
#[test]
fn refresh_config_items_adds_new_item_and_keeps_apps() {
    use crate::config::Item;

    let mut config = config_without_live_scans();
    let mut index = Index::build(&config, &Menus::default());

    // 実マシンをスキャンしない設定なので、保持を確かめる対象を直接差し込む
    index.apps = vec![Entry {
        azure: None,
        name: "Visual Studio Code".into(),
        breadcrumb: String::new(),
        path: r"C:\Start Menu\Visual Studio Code.lnk".into(),
        action: Action::LaunchApp,
        branch: None,
    }];
    index.apps_lower = search::LowerKeys::build_for(&index.apps);

    // お気に入り登録に相当する config の変更
    config.items.push(Item::Folder {
        name: "Waypoint source".into(),
        path: r"E:\waypoint\src".into(),
        open: None,
        icon: None,
        show_branch: false,
    });
    index.refresh_config_items(&config, &Menus::default());

    // 足した項目がすぐ検索できる
    let found = index.search("waypoint source");
    assert_eq!(found.len(), 1, "追加した項目が検索できない");
    assert_eq!(found[0].path, r"E:\waypoint\src");

    // `ps ` (FR-9.15.1) でも新しいフォルダをすぐ検索できる
    let terminal_found = index.search("ps waypoint source");
    assert_eq!(terminal_found.len(), 1, "ps 検索が新しいフォルダを拾えない");
    assert_eq!(terminal_found[0].action, Action::OpenInTerminal);

    // apps は再スキャンされていない
    assert_eq!(index.apps.len(), 1, "apps が再スキャンされて消えている");
    assert_eq!(index.search("a visual").len(), 1);
}

/// 軽量版の差し替えはブラウザタブ (`t ` プレフィックスの母集団) を消さない。
///
/// `configure` / `configure_dynamic` は差し替え後に `set_browser_tabs` を
/// 呼び直しているが、`refresh_azure_candidates` / `refresh_config_items` は呼んでいない。
/// これらが触るのは azure* / entries だけで tabs は素通しになる、という
/// 前提が崩れていないことを確かめる (崩れると `t ` 検索が静かに空になる)。
#[test]
fn lightweight_refreshes_keep_browser_tabs() {
    use crate::browser_tabs::{Browser, Tab};

    let config = config_without_live_scans();
    let mut index = Index::build(&config, &Menus::default());
    index.set_browser_tabs(&[(
        Browser::Chrome,
        Tab {
            id: 7,
            window_id: 1,
            title: "Rust Programming Language".into(),
            url: "https://www.rust-lang.org/".into(),
            source: None,
        },
    )]);
    assert_eq!(index.search("t rust").len(), 1, "前提: タブが検索できる");

    index.refresh_azure_candidates(
        &config.settings.quick_launch,
        crate::azure_devops::CachedCandidateGroups::default(),
    );
    assert_eq!(
        index.search("t rust").len(),
        1,
        "refresh_azure_candidates でタブが消えた"
    );

    index.refresh_config_items(&config, &Menus::default());
    assert_eq!(
        index.search("t rust").len(),
        1,
        "refresh_config_items でタブが消えた"
    );

    index.refresh_dynamic(&config, &Menus::default());
    assert_eq!(
        index.search("t rust").len(),
        1,
        "refresh_dynamic でタブが消えた"
    );
}

#[test]
fn refresh_config_items_clears_azure_cache_when_disabled_and_rebuilds_shortcuts() {
    let mut config = config_without_live_scans();
    config.settings.quick_launch.azure_devops.enabled = false;
    let mut index = Index::build(&config, &Menus::default());
    config.settings.quick_launch.azure_devops.enabled = true;
    index.azure_enabled = true;
    index.refresh_azure_candidates(
        &config.settings.quick_launch,
        crate::azure_devops::CachedCandidateGroups {
            pull_requests: vec![azure_candidate(
                crate::azure_devops::Kind::PullRequest,
                "PR 7: Cached PR",
            )],
            work_items: vec![azure_candidate(
                crate::azure_devops::Kind::WorkItem,
                "9: Cached WI",
            )],
        },
    );
    assert!(!index.azure_shortcuts.is_empty());
    assert_eq!(index.search("az pr cached").len(), 1);

    config.settings.quick_launch.azure_devops.enabled = false;
    index.refresh_config_items(&config, &Menus::default());
    assert!(index.azure.is_empty());
    assert!(index.azure_work_items.is_empty());
    assert!(index.azure_work_items_lower.is_empty());
    assert!(index.azure_shortcuts.is_empty());
    assert!(index.search("az pr cached").is_empty());
}

#[test]
fn a_live_work_item_replaces_the_older_title_and_state_in_the_search_cache() {
    use crate::azure_devops::Kind;

    let mut index = Index {
        azure_enabled: true,
        ..Index::default()
    };
    let mut cached = azure_candidate(Kind::WorkItem, "42: Previous title");
    cached.status = "Closed".into();
    cached.url = "https://dev.azure.com/org/project/_workitems/edit/42".into();
    let mut live = cached.clone();
    live.name = "42: New title".into();
    live.status = "Active".into();
    index.merge_cached_work_items(&[azure_entries::azure_candidate_entry(cached)]);
    index.merge_cached_work_items(&[azure_entries::azure_candidate_entry(live)]);

    let filter = WorkItemFilter {
        state: WorkItemState::Open,
        ..Default::default()
    };
    let found = index.search_cached_work_items(filter, "new title");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "42: New title");
    assert!(
        index
            .search_cached_work_items(Default::default(), "previous")
            .is_empty()
    );
    assert_eq!(index.azure_work_items.len(), 1);
}
