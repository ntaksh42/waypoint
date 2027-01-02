//! `Index::build` とその構築ヘルパー。

use crate::config::{Config, Item, OpenMode};
use crate::dynamic::Menus;
use crate::quick_launch_history::Ranking;

use super::index_azure::{AzureBuilt, azure_entries};
use super::rank::dedup_by_path;
use super::{Action, Entry, Index};

impl Index {
    pub fn build(config: &Config, dynamic: &Menus) -> Self {
        let mut config_entries = Vec::new();
        collect_items(
            &config.items,
            &config.variables,
            &mut Vec::new(),
            false,
            &|path| crate::git::branch_of(path),
            &mut config_entries,
        );

        let settings = &config.settings.quick_launch;
        let bookmarks = if settings.include_bookmarks {
            crate::bookmarks::scan()
                .into_iter()
                .map(|bookmark| Entry {
                    azure: None,
                    name: bookmark.name,
                    breadcrumb: bookmark.breadcrumb,
                    path: bookmark.url.clone(),
                    action: Action::OpenUrl(bookmark.url),
                    branch: None,
                })
                .collect()
        } else {
            Vec::new()
        };

        let history = if settings.include_browser_history {
            super::index_history::history_entries()
        } else {
            Vec::new()
        };

        let (azure, azure_work_items) = azure_entries(settings);
        let azure_shortcuts = super::azure_shortcut_entries(&settings.azure_devops);

        let apps = if settings.include_apps {
            crate::apps::scan()
                .into_iter()
                .map(|app| Entry {
                    azure: None,
                    name: app.name,
                    breadcrumb: String::new(),
                    path: app.shortcut_path,
                    action: Action::LaunchApp,
                    branch: None,
                })
                .collect()
        } else {
            Vec::new()
        };

        let bookmarks_lower = super::search::LowerKeys::build_for(&bookmarks);
        let history_lower = super::search::LowerKeys::build_for(&history);
        let apps_lower = super::search::LowerKeys::build_for(&apps);
        let azure_work_items_lower = super::search::LowerKeys::build_for(&azure_work_items);

        let (entries, entries_lower, windows, windows_lower) =
            dynamic_entries(&config_entries, settings, dynamic);
        let (terminal_folders, terminal_folders_lower) = terminal_folder_entries(&entries);
        let (editor_folders, editor_folders_lower) =
            editor_folder_entries(&entries, &settings.editor_command);
        let (claude_code_folders, claude_code_folders_lower) = claude_code_folder_entries(&entries);
        let (codex_folders, codex_folders_lower) = codex_folder_entries(&entries);

        Self {
            config_entries,
            entries,
            entries_lower,
            bookmarks,
            bookmarks_lower,
            history,
            history_lower,
            azure_enabled: settings.azure_devops.enabled,
            azure,
            azure_shortcuts,
            azure_new: super::azure_new::entries(&settings.azure_devops),
            azure_work_items,
            azure_work_items_lower,
            windows,
            windows_lower,
            apps,
            apps_lower,
            tabs: Vec::new(),
            tabs_lower: Vec::new(),
            terminal_folders,
            terminal_folders_lower,
            editor_folders,
            editor_folders_lower,
            claude_code_folders,
            claude_code_folders_lower,
            codex_folders,
            codex_folders_lower,
            search_paths: settings.search_paths,
            search_order: settings.into(),
            list_sections: settings.list_sections.clone(),
            azure_recent: settings.include_azure_recent,
            web_search: settings
                .include_web_search
                .then_some(settings.web_search_engine),
            windows_settings: settings.include_windows_settings,
            ranking: Ranking::load(),
            aliases: crate::quick_launch_aliases::Aliases::load(),
            prefix_list: super::prefix_list_entries(settings),
            editor_command: settings.editor_command.clone(),
        }
    }

    /// Recent/Frequent Folders と開いているウィンドウの一覧だけを差し替える。
    ///
    /// `apps` / `bookmarks` / `history` / `azure*` はスタートメニューの COM 解決や
    /// SQLite クエリを伴い、メニューを閉じるたびに作り直すには重すぎる
    /// (実測: スタートメニューの規模次第で数十 ms) 。実際に変わるのは
    /// Recent/Frequent Folders と開いているウィンドウだけなので、そこだけ
    /// 差し替えて残りは保持する (`refresh_dynamic` からの呼び出し用、
    /// `tray::actions::handle_dynamic_refreshed` 参照)。
    pub fn refresh_dynamic(&mut self, config: &Config, dynamic: &Menus) {
        let settings = &config.settings.quick_launch;
        let (entries, entries_lower, windows, windows_lower) =
            dynamic_entries(&self.config_entries, settings, dynamic);
        let (terminal_folders, terminal_folders_lower) = terminal_folder_entries(&entries);
        let (editor_folders, editor_folders_lower) =
            editor_folder_entries(&entries, &settings.editor_command);
        let (claude_code_folders, claude_code_folders_lower) = claude_code_folder_entries(&entries);
        let (codex_folders, codex_folders_lower) = codex_folder_entries(&entries);
        self.entries = entries;
        self.entries_lower = entries_lower;
        self.windows = windows;
        self.windows_lower = windows_lower;
        self.terminal_folders = terminal_folders;
        self.terminal_folders_lower = terminal_folders_lower;
        self.editor_folders = editor_folders;
        self.editor_folders_lower = editor_folders_lower;
        self.claude_code_folders = claude_code_folders;
        self.claude_code_folders_lower = claude_code_folders_lower;
        self.codex_folders = codex_folders;
        self.codex_folders_lower = codex_folders_lower;
    }

    /// config 由来の候補 (`config_entries`) に Recent/Frequent Folders を足し、
    /// `entries` / `windows` を組み直す。UI スレッドでは `.git/HEAD` を読まず、
    /// ブランチ名は直前の候補から引き継ぐ (新規分はバックグラウンド構築で埋まる)。
    pub fn refresh_config_items(&mut self, config: &Config, dynamic: &Menus) {
        let known: std::collections::HashMap<&str, &str> = self
            .config_entries
            .iter()
            .filter_map(|entry| Some((entry.path.as_str(), entry.branch.as_deref()?)))
            .collect();
        let mut config_entries = Vec::new();
        collect_items(
            &config.items,
            &config.variables,
            &mut Vec::new(),
            false,
            &|path| known.get(path).map(|branch| branch.to_string()),
            &mut config_entries,
        );
        self.config_entries = config_entries;
        let settings = &config.settings.quick_launch;
        self.search_paths = settings.search_paths;
        self.search_order = settings.into();
        self.list_sections = settings.list_sections.clone();
        self.azure_enabled = settings.azure_devops.enabled;
        self.azure_shortcuts = super::azure_shortcut_entries(&settings.azure_devops);
        self.azure_new = super::azure_new::entries(&settings.azure_devops);
        if !self.azure_enabled {
            self.azure.clear();
            self.azure_work_items.clear();
            self.azure_work_items_lower.clear();
        }
        self.azure_recent = settings.include_azure_recent;
        self.web_search = settings
            .include_web_search
            .then_some(settings.web_search_engine);
        self.windows_settings = settings.include_windows_settings;
        self.prefix_list = super::prefix_list_entries(settings);
        self.editor_command = settings.editor_command.clone();
        self.refresh_dynamic(config, dynamic);
    }

    /// 変換済みの Azure DevOps 候補を検索用の索引へ差し替える。
    ///
    /// UI スレッドで走るので、候補 → `Entry` / `LowerKeys` の変換は呼び出し元
    /// (同期完了時のバックグラウンドスレッド、`build_azure`) で済ませてある。
    /// ここは所有権を移すのと、件数の少ないショートカット類の組み直しだけ。
    /// 候補が前と同じなら何もせず `false` を返す。
    pub(crate) fn install_azure(
        &mut self,
        settings: &crate::config::QuickLaunchSettings,
        built: AzureBuilt,
    ) -> bool {
        let shortcuts = super::azure_shortcut_entries(&settings.azure_devops);
        let new = super::azure_new::entries(&settings.azure_devops);
        if self.azure == built.azure
            && self.azure_work_items == built.work_items
            && self.azure_shortcuts == shortcuts
            && self.azure_new == new
        {
            return false;
        }
        self.azure = built.azure;
        self.azure_work_items = built.work_items;
        self.azure_work_items_lower = built.work_items_lower;
        self.azure_shortcuts = shortcuts;
        self.azure_new = new;
        true
    }

    /// 候補の変換と差し替えを続けて行う。テスト・ベンチ用。
    #[cfg(test)]
    pub(crate) fn refresh_azure_candidates(
        &mut self,
        settings: &crate::config::QuickLaunchSettings,
        groups: crate::azure_devops::CachedCandidateGroups,
    ) {
        let built = super::index_azure::build_azure(&settings.azure_devops, groups);
        self.install_azure(settings, built);
    }

    /// 拡張から届いた全ブラウザのタブ一覧で、検索用候補を差し替える。
    /// タブの URL / タイトルは常駐プロセスのメモリだけに置き、設定や履歴には保存しない。
    pub(crate) fn set_browser_tabs(
        &mut self,
        tabs: &[(crate::browser_tabs::Browser, crate::browser_tabs::Tab)],
    ) {
        self.tabs = tabs
            .iter()
            .map(|(browser, tab)| Entry {
                azure: None,
                name: if !tab.title.trim().is_empty() {
                    tab.title.clone()
                } else {
                    tab.url.clone()
                },
                breadcrumb: format!("{} — Current Tab", browser.label()),
                path: tab.url.clone(),
                action: Action::FocusBrowserTab(crate::browser_tabs::TabTarget {
                    browser: *browser,
                    tab_id: tab.id,
                    window_id: tab.window_id,
                    url: tab.url.clone(),
                    source: tab.source,
                    focus_only: false,
                }),
                branch: None,
            })
            .collect();
        self.tabs_lower = super::search::LowerKeys::build_for(&self.tabs);
    }
}

/// config 由来の候補 (`config_entries`) に Recent/Frequent Folders を足して
/// 重複排除し、開いているウィンドウの一覧と合わせて返す。
/// `Index::build` と `Index::refresh_dynamic` の共通部分。
fn dynamic_entries(
    config_entries: &[Entry],
    settings: &crate::config::QuickLaunchSettings,
    dynamic: &Menus,
) -> (
    Vec<Entry>,
    Vec<super::search::LowerKeys>,
    Vec<Entry>,
    Vec<super::search::LowerKeys>,
) {
    let mut entries = config_entries.to_vec();
    if settings.include_recent_folders {
        entries.extend(dynamic.recent_folders.iter().map(|item| Entry {
            azure: None,
            name: item.name.clone(),
            breadcrumb: "Recent Folders".to_string(),
            path: item.path.clone(),
            action: Action::OpenFolder(OpenMode::NewWindow),
            branch: None,
        }));
    }
    if settings.include_frequent_folders {
        entries.extend(dynamic.frequent_folders.iter().map(|item| Entry {
            azure: None,
            name: item.name.clone(),
            breadcrumb: "Frequent Folders".to_string(),
            path: item.path.clone(),
            action: Action::OpenFolder(OpenMode::NewWindow),
            branch: None,
        }));
    }
    let windows = if settings.include_open_windows {
        dynamic
            .all_windows
            .iter()
            .map(|window| Entry {
                azure: None,
                name: window.title.clone(),
                // プロセス名も breadcrumb に含めて検索対象にする。
                // タイトルにアプリ名が出ないウィンドウも `w chrome` で探せる。
                breadcrumb: if window.process_name.is_empty() {
                    "Open Windows".to_string()
                } else {
                    format!("Open Windows — {}", window.process_name)
                },
                path: String::new(),
                action: Action::FocusWindow(window.hwnd),
                branch: None,
            })
            .collect()
    } else {
        Vec::new()
    };

    let entries = dedup_by_path(entries);
    let entries_lower = super::search::LowerKeys::build_for(&entries);
    let windows_lower = super::search::LowerKeys::build_for(&windows);
    (entries, entries_lower, windows, windows_lower)
}

/// `entries` のうちフォルダだけを `Action::OpenInTerminal` に差し替えた索引を作る
/// (`ps ` プレフィックス、FR-9.15.1)。newWindow/reuse の区別は持たないため、
/// 元の `OpenMode` は捨てる。
fn terminal_folder_entries(entries: &[Entry]) -> (Vec<Entry>, Vec<super::search::LowerKeys>) {
    let terminal_folders: Vec<Entry> = entries
        .iter()
        .filter(|entry| matches!(entry.action, Action::OpenFolder(_)))
        .map(|entry| Entry {
            azure: None,
            name: entry.name.clone(),
            breadcrumb: entry.breadcrumb.clone(),
            path: entry.path.clone(),
            action: Action::OpenInTerminal,
            branch: entry.branch.clone(),
        })
        .collect();
    let terminal_folders_lower = super::search::LowerKeys::build_for(&terminal_folders);
    (terminal_folders, terminal_folders_lower)
}

/// `entries` のうちフォルダだけを `Action::OpenInEditor` に差し替えた索引を作る。
/// 新規データソースは持たず、`ed ` プレフィックスでの絞り込みだけに使う。
fn editor_folder_entries(
    entries: &[Entry],
    editor_command: &str,
) -> (Vec<Entry>, Vec<super::search::LowerKeys>) {
    let editor_folders: Vec<Entry> = entries
        .iter()
        .filter(|entry| matches!(entry.action, Action::OpenFolder(_)))
        .map(|entry| Entry {
            azure: None,
            name: entry.name.clone(),
            breadcrumb: entry.breadcrumb.clone(),
            path: entry.path.clone(),
            action: Action::OpenInEditor(editor_command.to_string()),
            branch: entry.branch.clone(),
        })
        .collect();
    let editor_folders_lower = super::search::LowerKeys::build_for(&editor_folders);
    (editor_folders, editor_folders_lower)
}

/// `entries` のうちフォルダだけを `cc ` 用の `Action::ReplaceQuery` に
/// 差し替えた索引を作る (FR-9.15.4)。選択すると検索欄が
/// `cc <folder> ` へ置き換わり、続けてセッション名を入力させる。
fn claude_code_folder_entries(entries: &[Entry]) -> (Vec<Entry>, Vec<super::search::LowerKeys>) {
    let claude_code_folders: Vec<Entry> = entries
        .iter()
        .filter(|entry| matches!(entry.action, Action::OpenFolder(_)))
        .map(|entry| Entry {
            azure: None,
            name: entry.name.clone(),
            breadcrumb: entry.breadcrumb.clone(),
            path: entry.path.clone(),
            action: Action::ReplaceQuery(format!("{}{} ", super::CLAUDE_CODE_PREFIX, entry.path)),
            branch: entry.branch.clone(),
        })
        .collect();
    let claude_code_folders_lower = super::search::LowerKeys::build_for(&claude_code_folders);
    (claude_code_folders, claude_code_folders_lower)
}

/// `entries` のうちフォルダだけを `Action::OpenCodex` に差し替えた索引を作る
/// (FR-9.15.5)。Codex CLI には表示名の指定が無いため、`cc ` と違って
/// 検索欄の補完を挟まず、選択で即起動する。
fn codex_folder_entries(entries: &[Entry]) -> (Vec<Entry>, Vec<super::search::LowerKeys>) {
    let codex_folders: Vec<Entry> = entries
        .iter()
        .filter(|entry| matches!(entry.action, Action::OpenFolder(_)))
        .map(|entry| Entry {
            azure: None,
            action: Action::OpenCodex,
            ..entry.clone()
        })
        .collect();
    let codex_folders_lower = super::search::LowerKeys::build_for(&codex_folders);
    (codex_folders, codex_folders_lower)
}

/// `inherited_show_branch` は祖先 Submenu の showBranch が真だったか。
/// 真なら配下の Folder は自身の showBranch を問わずブランチ名を持たせる
/// 設定した `showBranch` の継承規則に従う。
/// `branch_of` はブランチ名の取得元 (ディスクを読むか、既知の値を引くか)。
fn collect_items(
    items: &[Item],
    variables: &std::collections::BTreeMap<String, String>,
    parents: &mut Vec<String>,
    inherited_show_branch: bool,
    branch_of: &dyn Fn(&str) -> Option<String>,
    entries: &mut Vec<Entry>,
) {
    for item in items {
        match item {
            Item::Folder {
                name,
                path,
                open,
                show_branch,
                ..
            } => {
                if let Some(path) = crate::config::expand(path, variables) {
                    // ブランチ名の付与は構築時に済ませる。表示経路では読まない。
                    let branch = (inherited_show_branch || *show_branch)
                        .then(|| branch_of(&path))
                        .flatten();
                    entries.push(Entry {
                        azure: None,
                        name: name.clone(),
                        breadcrumb: parents.join(" > "),
                        path,
                        action: Action::OpenFolder(open.unwrap_or_default()),
                        branch,
                    });
                }
            }
            Item::File { name, path, .. } => {
                if let Some(path) = crate::config::expand(path, variables) {
                    entries.push(Entry {
                        azure: None,
                        name: name.clone(),
                        breadcrumb: parents.join(" > "),
                        path,
                        action: Action::OpenWithDefaultHandler,
                        branch: None,
                    });
                }
            }
            Item::SpecialFolder {
                name,
                known_folder,
                open,
            } => {
                if let Some(path) = crate::known_folder::resolve(known_folder) {
                    entries.push(Entry {
                        azure: None,
                        name: name.clone(),
                        breadcrumb: parents.join(" > "),
                        path,
                        action: Action::OpenFolder(open.unwrap_or_default()),
                        branch: None,
                    });
                }
            }
            Item::Shell { name, target } => {
                entries.push(Entry {
                    azure: None,
                    name: name.clone(),
                    breadcrumb: parents.join(" > "),
                    path: target.clone(),
                    action: Action::OpenWithDefaultHandler,
                    branch: None,
                });
            }
            Item::Submenu {
                name,
                items,
                show_branch,
            } => {
                parents.push(name.clone());
                collect_items(
                    items,
                    variables,
                    parents,
                    inherited_show_branch || *show_branch,
                    branch_of,
                    entries,
                );
                parents.pop();
            }
            Item::Separator { .. } => {}
        }
    }
}
