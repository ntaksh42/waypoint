use super::super::*;
use super::fixture::config_without_live_scans;
use crate::config::Config;
use crate::dynamic::Menus;

/// showBranch が真の Folder は、このリポジトリ自身を指せば
/// Entry::branch にブランチ名が入る。
#[test]
fn folder_with_show_branch_carries_branch_name() {
    let config = Config {
        items: vec![Item::Folder {
            name: "waypoint".to_string(),
            path: env!("CARGO_MANIFEST_DIR").to_string(),
            open: None,
            icon: None,
            show_branch: true,
        }],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let found = index.search("waypoint");
    assert_eq!(found.len(), 1);
    assert!(found[0].branch.is_some());
}

/// showBranch が偽なら、同じパスでもブランチ名を読まない (オプトイン) 。
#[test]
fn folder_without_show_branch_has_no_branch() {
    let config = Config {
        items: vec![Item::Folder {
            name: "waypoint".to_string(),
            path: env!("CARGO_MANIFEST_DIR").to_string(),
            open: None,
            icon: None,
            show_branch: false,
        }],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let found = index.search("waypoint");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].branch, None);
}

/// Submenu の showBranch は配下の Folder (自身は showBranch=false) へ
/// 継承される。
#[test]
fn submenu_show_branch_is_inherited_by_child_folders() {
    let config = Config {
        items: vec![Item::Submenu {
            name: "Repos".to_string(),
            items: vec![Item::Folder {
                name: "waypoint".to_string(),
                path: env!("CARGO_MANIFEST_DIR").to_string(),
                open: None,
                icon: None,
                show_branch: false,
            }],
            show_branch: true,
        }],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let found = index.search("waypoint");
    assert_eq!(found.len(), 1);
    assert!(found[0].branch.is_some());
}

fn branch_folder_config(path: &str, show_branch: bool) -> Config {
    Config {
        items: vec![Item::Folder {
            name: "waypoint".to_string(),
            path: path.to_string(),
            open: None,
            icon: None,
            show_branch,
        }],
        ..config_without_live_scans()
    }
}

/// UI スレッドで走る `refresh_config_items` は `.git/HEAD` を読まない。
/// 構築済みの索引が持つブランチ名を引き継ぎ、新しく showBranch になった
/// 項目はバックグラウンド構築が埋めるまで None のままにする
/// (ネットワークパスで UI スレッドが固まるのを避ける)。
#[test]
fn refresh_config_items_reuses_branch_without_reading_disk() {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut index = Index::build(&branch_folder_config(root, true), &Menus::default());
    let built = index.search("waypoint")[0].branch.clone();
    assert!(built.is_some());

    // 同じパス: 引き継ぐ
    index.refresh_config_items(&branch_folder_config(root, true), &Menus::default());
    assert_eq!(index.search("waypoint")[0].branch, built);

    // 別パス (ディスク上では読める) : 読まずに None
    let sub = format!(r"{root}\src");
    index.refresh_config_items(&branch_folder_config(&sub, true), &Menus::default());
    assert_eq!(index.search("waypoint")[0].branch, None);

    // showBranch が外れたら、引き継いだ値も消える
    index.refresh_config_items(&branch_folder_config(root, false), &Menus::default());
    assert_eq!(index.search("waypoint")[0].branch, None);
}

#[test]
fn open_folder_entry_converts_to_folder_item_with_same_open_mode() {
    let entry = Entry {
        azure: None,
        name: "Docs".into(),
        breadcrumb: String::new(),
        path: r"E:\waypoint\docs".into(),
        action: Action::OpenFolder(OpenMode::Reuse),
        branch: None,
    };
    let item = entry.to_item().expect("folder entries are addable");
    assert_eq!(
        item,
        Item::Folder {
            name: "Docs".into(),
            path: r"E:\waypoint\docs".into(),
            open: Some(OpenMode::Reuse),
            icon: None,
            show_branch: false,
        }
    );
}

#[test]
fn favorite_can_be_readded_with_a_literal_percent_in_its_path() {
    let entry = path_entry(r"C:\Coverage 90%").unwrap();
    let mut config = Config {
        items: vec![Item::Folder {
            name: entry.name.clone(),
            path: entry.path.clone(),
            open: None,
            icon: None,
            show_branch: false,
        }],
        ..Config::default()
    };
    assert!(config.item_paths().is_empty());

    let favorite = entry.to_item().unwrap();
    assert!(config.add_item_if_new(favorite.clone()));
    assert_eq!(config.item_paths(), [entry.path]);
    assert!(!config.add_item_if_new(favorite));
}

#[test]
fn favorite_keeps_literal_braces_in_the_path_even_if_the_folder_name_matches_a_variable() {
    let entry = path_entry(r"C:\{Project}\Draft{ 90%").unwrap();
    let mut config = Config {
        variables: [("Project".into(), "Another folder".into())].into(),
        ..Config::default()
    };

    assert!(config.add_item_if_new(entry.to_item().unwrap()));
    assert_eq!(config.item_paths(), [entry.path]);
}

/// FocusWindow / OpenUrl は config へ永続化できないので、
/// お気に入り登録の対象外として None を返す。
#[test]
fn window_and_url_entries_are_not_addable() {
    let window = Entry {
        azure: None,
        name: "Notepad".into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::FocusWindow(1),
        branch: None,
    };
    let url = Entry {
        azure: None,
        name: "Example".into(),
        breadcrumb: String::new(),
        path: "https://example.com/".into(),
        action: Action::OpenUrl("https://example.com/".into()),
        branch: None,
    };
    assert!(window.to_item().is_none());
    assert!(url.to_item().is_none());
}

/// Everything の結果 (`OpenWithDefaultHandler`) は実際のパスを見て
/// フォルダかファイルかを判定する。このリポジトリ自身を使って確認する。
#[test]
fn everything_result_becomes_folder_item_when_path_is_a_directory() {
    let entry = Entry {
        azure: None,
        name: "src".into(),
        breadcrumb: String::new(),
        path: format!("{}\\src", env!("CARGO_MANIFEST_DIR")),
        action: Action::OpenWithDefaultHandler,
        branch: None,
    };
    let item = entry.to_item().expect("existing directories are addable");
    assert!(matches!(item, Item::Folder { .. }));
}

#[test]
fn everything_result_becomes_file_item_when_path_is_not_a_directory() {
    let entry = Entry {
        azure: None,
        name: "Cargo.toml".into(),
        breadcrumb: String::new(),
        path: format!("{}\\Cargo.toml", env!("CARGO_MANIFEST_DIR")),
        action: Action::OpenWithDefaultHandler,
        branch: None,
    };
    let item = entry.to_item().expect("existing files are addable");
    assert!(matches!(item, Item::File { .. }));
}

#[test]
fn shell_target_entry_converts_back_to_shell_item() {
    let entry = Entry {
        azure: None,
        name: "This PC".into(),
        breadcrumb: String::new(),
        path: "shell:MyComputerFolder".into(),
        action: Action::OpenWithDefaultHandler,
        branch: None,
    };
    assert_eq!(
        entry.to_item(),
        Some(Item::Shell {
            name: "This PC".into(),
            target: "shell:MyComputerFolder".into(),
        })
    );
}

#[test]
fn launch_app_entry_converts_to_file_item() {
    let entry = Entry {
        azure: None,
        name: "Visual Studio Code".into(),
        breadcrumb: String::new(),
        path: r"C:\Start Menu\Visual Studio Code.lnk".into(),
        action: Action::LaunchApp,
        branch: None,
    };
    let item = entry.to_item().expect("apps are addable");
    assert_eq!(
        item,
        Item::File {
            name: "Visual Studio Code".into(),
            path: r"C:\Start Menu\Visual Studio Code.lnk".into(),
            icon: None,
        }
    );
}

#[test]
fn dedup_preserves_url_path_and_query_case_while_folding_host_and_local_paths() {
    let config = Config {
        items: vec![
            Item::Shell {
                name: "Repo Upper".into(),
                target: "https://example.com/Repo?Key=A".into(),
            },
            Item::Shell {
                name: "Repo Same".into(),
                target: "HTTPS://EXAMPLE.COM/Repo?Key=A".into(),
            },
            Item::Shell {
                name: "Repo Lower".into(),
                target: "https://example.com/repo?Key=a".into(),
            },
            Item::Folder {
                name: "Docs First".into(),
                path: r"C:\Work\Docs".into(),
                open: None,
                icon: None,
                show_branch: false,
            },
            Item::Folder {
                name: "Docs Dup".into(),
                path: r"c:\work\docs".into(),
                open: None,
                icon: None,
                show_branch: false,
            },
        ],
        ..config_without_live_scans()
    };
    let index = Index::build(&config, &Menus::default());
    let repos: Vec<_> = index
        .search("repo")
        .into_iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(repos.len(), 2);
    assert!(repos.contains(&"Repo Upper"));
    assert!(repos.contains(&"Repo Lower"));
    let docs: Vec<_> = index
        .search("docs")
        .into_iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(docs, ["Docs First"]);
}
