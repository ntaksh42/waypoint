//! 検索・スコアリング。

use crate::azure_devops::Kind;

use super::azure::{AzureCommand, azure_command};
use super::azure_entries::azure_command_entries;
use super::rank::{search_entries_cached, search_entries_cached_multi};
use super::{
    APPS_PREFIX, AZURE_DEVOPS_PREFIX, BOOKMARK_PREFIX, CLAUDE_CODE_PREFIX, CODEX_PREFIX,
    EDITOR_PREFIX, Entry, HISTORY_PREFIX, Index, TABS_PREFIX, TERMINAL_PREFIX, WINDOW_PREFIX,
};

/// `t ` でタブを 1 件も受け取っていないときの候補 (FR-9.17.1)。
static TAB_SETUP_GUIDE: std::sync::LazyLock<Entry> = std::sync::LazyLock::new(|| Entry {
    azure: None,
    name: "No browser tabs received".to_string(),
    breadcrumb: "Set up the Waypoint Tab Bridge extension in Chrome / Edge".to_string(),
    path: String::new(),
    action: super::Action::OpenTabSetupGuide,
    branch: None,
});

/// `Entry::name` / `breadcrumb` / `path` の小文字化済みキャッシュ。
///
/// `Index::build` 時に候補 1 件につき 1 回だけ計算する。キー入力のたびに
/// 全候補分の `to_lowercase` を再アロケーションしていたのが検索の主要な
/// コストだったため (候補数千件規模で無視できない遅延になる)、`entries` /
/// `bookmarks` / `history` など件数が伸びやすい候補群にはこれを使う。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LowerKeys {
    name: String,
    breadcrumb: String,
    pub(super) path: String,
}

/// スコアリングが見る、小文字化済みのフィールド一式。
///
/// `path` は「マッチ対象に含めるか」(`search_paths`) を反映した `Option`、
/// `path_lower` は常に実体。使用履歴の順位付け (`Ranking::rank_lower`) が
/// パスの小文字化を要求するため、マッチ対象でなくても値自体は必要になる。
#[derive(Debug, Clone, Copy)]
pub(super) struct Fields<'a> {
    pub(super) name: &'a str,
    pub(super) breadcrumb: &'a str,
    pub(super) path: Option<&'a str>,
    pub(super) path_lower: &'a str,
}

impl<'a> Fields<'a> {
    /// 事前計算済みの `LowerKeys` から組み立てる。
    pub(super) fn from_keys(keys: &'a LowerKeys, search_paths: bool) -> Self {
        Self {
            name: &keys.name,
            breadcrumb: &keys.breadcrumb,
            path: search_paths.then_some(keys.path.as_str()),
            path_lower: &keys.path,
        }
    }
}

impl LowerKeys {
    pub(crate) fn new(entry: &Entry) -> Self {
        Self {
            name: entry.name.to_lowercase(),
            breadcrumb: if entry.azure.is_some() {
                azure_breadcrumb_key(entry)
            } else {
                entry.breadcrumb.to_lowercase()
            },
            path: entry.path.to_lowercase(),
        }
    }

    pub(crate) fn build_for(entries: &[Entry]) -> Vec<Self> {
        entries.iter().map(Self::new).collect()
    }

    /// 名前と、breadcrumb の代わりに照合する検索語から作るキー
    /// (Windows 設定の別名、FR-9.29)。表示用の breadcrumb は照合しない。
    pub(crate) fn from_name_and_keywords(name: &str, keywords: &str) -> Self {
        Self {
            name: name.to_lowercase(),
            breadcrumb: keywords.to_lowercase(),
            path: String::new(),
        }
    }

    /// 名前だけをマッチ対象にする検索キー。固定のコマンド候補 (FR-9.20)
    /// 向け。breadcrumb は説明文なので、そのまま検索対象にすると
    /// "Open waypoint settings" が `waypoint` や `open` のような普通の
    /// 検索語に tier4 / tier7 で一致し、無関係な検索へ割り込んでしまう
    /// (実測でフォルダ検索の結果に混ざった)。表示には使うのでキーだけ空にする。
    pub(crate) fn build_for_names(entries: &[Entry]) -> Vec<Self> {
        entries
            .iter()
            .map(|entry| Self {
                name: entry.name.to_lowercase(),
                breadcrumb: String::new(),
                path: String::new(),
            })
            .collect()
    }
}

/// Azure DevOps 候補の breadcrumb の検索キー。全候補に共通の前置き
/// `Azure DevOps — ` を外し (`az azure` で全件が一致しないように)、
/// PR の source branch を足す (Completed の PR 履歴やライブ検索の結果は
/// breadcrumb にブランチを含まないため)。
fn azure_breadcrumb_key(entry: &Entry) -> String {
    let breadcrumb = entry.breadcrumb.to_lowercase();
    let mut key = breadcrumb
        .strip_prefix("azure devops — ")
        .map(str::to_string)
        .unwrap_or(breadcrumb);
    if let Some(branch) = &entry.branch {
        key.push_str(" — ");
        key.push_str(&branch.to_lowercase());
    }
    key
}

impl Index {
    pub(crate) fn search_paths_for(&self, query: &str) -> bool {
        if [BOOKMARK_PREFIX, HISTORY_PREFIX, TABS_PREFIX]
            .iter()
            .any(|prefix| query.starts_with(prefix))
        {
            true
        } else if [WINDOW_PREFIX, APPS_PREFIX]
            .iter()
            .any(|prefix| query.starts_with(prefix))
        {
            false
        } else {
            self.search_paths
        }
    }

    /// 閉じたウィンドウの候補を索引から外す (FR-9.8.5)。フル再構築せず、
    /// 次の `refresh_dynamic` までの間だけ一覧に残らないようにする。
    pub(crate) fn remove_window(&mut self, hwnd: isize) {
        if let Some(pos) = self
            .windows
            .iter()
            .position(|entry| matches!(entry.action, super::Action::FocusWindow(h) if h == hwnd))
        {
            self.windows.remove(pos);
            self.windows_lower.remove(pos);
        }
    }

    /// `cc ` の入力が索引内の確定済みフォルダを指す場合だけ起動候補を返す。
    pub(crate) fn claude_code_entry(&self, query: &str) -> Option<Entry> {
        let entry = super::claude_code_entry(query)?;
        self.claude_code_folders
            .iter()
            .any(|folder| folder.path.eq_ignore_ascii_case(&entry.path))
            .then_some(entry)
    }

    /// プレフィックス入力中は、対応する検索対象だけを検索する。
    pub fn search(&self, query: &str) -> Vec<&Entry> {
        if query == super::PREFIX_LIST_QUERY {
            return self.prefix_list.iter().collect();
        }
        // `al ` は行を組み立てるので `quick_launch_window` が `alias_rows` を使う
        if query.starts_with(super::ALIAS_LIST_PREFIX) {
            return Vec::new();
        }
        // `cc ` はまずフォルダ候補を `ps `/`ed ` と同じく絞り込み表示する。
        // フォルダ候補の選択 (`Action::ReplaceQuery`) で確定した `<folder> ` が
        // 先頭に来たら、セッション名の入力へ進んだとみなし、確定候補 1 件の
        // 組み立てへ切り替える (`quick_launch_window::search` の `claude_code_entry`)。
        if let Some(rest) = query.strip_prefix(CLAUDE_CODE_PREFIX) {
            // `<folder> ` で始まるか。打鍵ごとに全フォルダ分の format! を確保しない
            let session_name_started = self.claude_code_folders.iter().any(|entry| {
                rest.strip_prefix(entry.path.as_str())
                    .is_some_and(|tail| tail.starts_with(' '))
            });
            if session_name_started {
                return Vec::new();
            }
            return search_entries_cached(
                &self.claude_code_folders,
                &self.claude_code_folders_lower,
                rest,
                self.search_paths,
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(BOOKMARK_PREFIX) {
            return search_entries_cached(
                &self.bookmarks,
                &self.bookmarks_lower,
                rest,
                self.search_paths_for(query),
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(HISTORY_PREFIX) {
            return search_entries_cached(
                &self.history,
                &self.history_lower,
                rest,
                self.search_paths_for(query),
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(WINDOW_PREFIX) {
            return search_entries_cached(
                &self.windows,
                &self.windows_lower,
                rest,
                self.search_paths_for(query),
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(APPS_PREFIX) {
            return search_entries_cached(
                &self.apps,
                &self.apps_lower,
                rest,
                self.search_paths_for(query),
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(super::WINDOWS_SETTINGS_PREFIX) {
            if !self.windows_settings {
                return Vec::new();
            }
            let (settings, keys, _) = super::windows_setting_entries();
            return search_entries_cached(settings, keys, rest, false, &self.ranking);
        }
        if let Some(rest) = query.strip_prefix(TABS_PREFIX) {
            // 拡張からまだ 1 件も届いていないなら、0 件の代わりに導入案内を出す
            if self.tabs.is_empty() {
                return vec![&TAB_SETUP_GUIDE];
            }
            return search_entries_cached(
                &self.tabs,
                &self.tabs_lower,
                rest,
                self.search_paths_for(query),
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(CODEX_PREFIX) {
            return search_entries_cached(
                &self.codex_folders,
                &self.codex_folders_lower,
                rest,
                self.search_paths,
                &self.ranking,
            );
        }
        if let Some(rest) = query.strip_prefix(TERMINAL_PREFIX) {
            return search_entries_cached(
                &self.terminal_folders,
                &self.terminal_folders_lower,
                rest,
                self.search_paths,
                &self.ranking,
            );
        }
        if query.starts_with(super::WORKSPACE_PREFIX) {
            return Vec::new();
        }
        if let Some(rest) = query.strip_prefix(EDITOR_PREFIX) {
            return search_entries_cached(
                &self.editor_folders,
                &self.editor_folders_lower,
                rest,
                self.search_paths,
                &self.ranking,
            );
        }
        // `??` は索引を引かず入力から候補を組み立てるため、ここでは
        // 何も返さない (FR-9.21)。実体の生成は Azure のライブ検索と同じく
        // `quick_launch_window::search` が行う。
        if query.starts_with(super::WEB_SEARCH_PREFIX) {
            return Vec::new();
        }
        if query == AZURE_DEVOPS_PREFIX {
            return self
                .azure_shortcuts
                .iter()
                .chain(azure_command_entries())
                .collect();
        }
        let completions = if let Some(command_text) = super::azure::incomplete_azure_command(query)
        {
            // コマンド名だけで照合する。説明文も対象にすると `az alice` が
            // `az optimize` の説明 "Automatically rank ... activity" に fuzzy で
            // 一致し、無関係な補完候補が検索結果へ混ざってしまう。
            let commands = azure_command_entries();
            search_entries_cached(
                commands,
                &LowerKeys::build_for_names(commands),
                command_text,
                false,
                &self.ranking,
            )
        } else {
            Vec::new()
        };
        if let Some((command, rest)) = azure_command(query) {
            return match command {
                AzureCommand::New => super::azure_new::search(&self.azure_new, rest),
                AzureCommand::All => completions
                    .into_iter()
                    .chain(super::azure_search::search(
                        self.azure
                            .iter()
                            .map(|entry| (&entry.entry, &entry.lower))
                            .chain(
                                self.azure_work_items
                                    .iter()
                                    .zip(&self.azure_work_items_lower),
                            ),
                        rest,
                        true,
                        &self.ranking,
                    ))
                    .collect(),
                AzureCommand::PullRequests(filter) => {
                    let (scope, rest) = super::split_repository_query(rest);
                    super::azure_search::search(
                        self.azure
                            .iter()
                            .filter(|entry| {
                                entry.kind == crate::azure_devops::Kind::PullRequest
                                    && scope.is_none_or(|scope| {
                                        super::repository_matches_url(scope, &entry.entry.path)
                                    })
                                    && filter.status.matches(&entry.status)
                                    && (!filter.mine || entry.is_mine)
                                    && (!filter.author || entry.is_author)
                                    && (!filter.reviewer || entry.is_reviewer)
                                    && (!filter.needs_review || entry.needs_my_review)
                                    && (!filter.waiting || entry.waiting_for_others)
                                    && (!filter.draft || entry.is_draft)
                                    && (!filter.ready || entry.ready_to_complete)
                                    && (!filter.stale || entry.is_stale)
                            })
                            .map(|entry| (&entry.entry, &entry.lower)),
                        rest,
                        true,
                        &self.ranking,
                    )
                }
                AzureCommand::Projects => super::azure_search::search(
                    self.azure
                        .iter()
                        .filter(|entry| entry.kind == crate::azure_devops::Kind::Project)
                        .map(|entry| (&entry.entry, &entry.lower)),
                    rest,
                    true,
                    &self.ranking,
                ),
                // Pipeline は永続キャッシュを持たない (Live 検索専用) ので、
                // Work Item のライブ検索と同じく同期検索では何も返さない。
                // 実際の検索は `quick_launch_window::search` が
                // `search_pipelines_live_async` を叩いて行う。
                AzureCommand::Pipelines(_) | AzureCommand::WorkItems(_) | AzureCommand::Suggest => {
                    Vec::new()
                }
            };
        }
        let (builtins, builtins_lower) = super::builtin_command_entries();
        // Windows 設定は名前だけで照合する (FR-9.29)。無効時は空で渡す
        let (settings, _, settings_names) = if self.windows_settings {
            super::windows_setting_entries()
        } else {
            (&[][..], &[][..], &[][..])
        };
        let (azure, work_items, work_items_lower) =
            if !self.azure_enabled || query.trim().is_empty() {
                (&[][..], &[][..], &[][..])
            } else {
                (
                    self.azure.as_slice(),
                    self.azure_work_items.as_slice(),
                    self.azure_work_items_lower.as_slice(),
                )
            };
        let azure = azure.iter().filter_map(|item| {
            matches!(
                item.entry.azure.as_ref().map(|meta| meta.kind),
                Some(Kind::PullRequest | Kind::Project)
            )
            .then_some((&item.entry, &item.lower))
        });
        let work_items = work_items
            .iter()
            .zip(work_items_lower)
            .filter(|(entry, _)| {
                entry
                    .azure
                    .as_ref()
                    .is_some_and(|meta| meta.kind == Kind::WorkItem)
            });
        search_entries_cached_multi(
            &[
                (&self.entries, &self.entries_lower),
                (&self.windows, &self.windows_lower),
                (&self.tabs, &self.tabs_lower),
                (&self.bookmarks, &self.bookmarks_lower),
                (&self.apps, &self.apps_lower),
                (builtins, builtins_lower),
                (settings, settings_names),
            ],
            azure.chain(work_items),
            query,
            self.search_paths,
            &self.ranking,
            self.search_order,
        )
    }

    /// 絞り込みなし (空クエリ) のときに、Spotlight 風の区分見出し付き一覧を返す。
    /// 区分ごとに使用頻度順の上位 `SECTION_LIMIT` 件だけを載せ、一覧が
    /// 縦に伸びすぎないようにする。空の区分は含めない。
    pub fn sections(&self) -> Vec<(&'static str, Vec<&Entry>)> {
        const SECTION_LIMIT: usize = 6;
        [
            ("Folders", &self.entries, &self.entries_lower),
            ("Open Windows", &self.windows, &self.windows_lower),
            ("Bookmarks", &self.bookmarks, &self.bookmarks_lower),
            ("History", &self.history, &self.history_lower),
            ("Apps", &self.apps, &self.apps_lower),
        ]
        .into_iter()
        .filter_map(|(label, source, lower)| {
            let top = search_entries_cached(source, lower, "", self.search_paths, &self.ranking)
                .into_iter()
                .take(SECTION_LIMIT)
                .collect::<Vec<_>>();
            (!top.is_empty()).then_some((label, top))
        })
        .collect()
    }

    /// Work Item キャッシュは Index 構築時に読み込み済み。Quick Launch の
    /// キー入力経路では SQLite に触れず、ここで即時に候補の有無を判定する。
    /// `entries_lower` 等と同じく事前計算済みの `LowerKeys` を使う
    /// (毎キー入力で `to_lowercase` をやり直すと、事前キャッシュ化で
    /// 母集団が数百件規模に増えたときに体感できるカクつきになる。実測)。
    pub fn search_cached_work_items(
        &self,
        filter: super::WorkItemFilter,
        query: &str,
    ) -> Vec<&Entry> {
        super::azure_search::search(
            self.azure_work_items
                .iter()
                .zip(&self.azure_work_items_lower)
                .filter(|(entry, _)| filter.matches(entry.azure.as_ref())),
            query,
            true,
            &self.ranking,
        )
    }

    /// ライブ API の結果をメモリ上のキャッシュにも反映する。
    pub fn merge_cached_work_items(&mut self, entries: &[Entry]) {
        for entry in entries {
            if let Some(index) = self
                .azure_work_items
                .iter()
                .position(|cached| cached.path == entry.path)
            {
                if self.azure_work_items[index] != *entry {
                    self.azure_work_items_lower[index] = LowerKeys::new(entry);
                    self.azure_work_items[index] = entry.clone();
                }
            } else {
                self.azure_work_items_lower.push(LowerKeys::new(entry));
                self.azure_work_items.push(entry.clone());
            }
        }
    }
}
