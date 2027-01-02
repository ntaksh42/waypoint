//! Quick Launch の検索インデックスと順位付け。
//!
//! Win32 の表示部分とは分離し、キー入力中はこのメモリ上のデータだけを検索する。

use fuzzy_matcher::skim::SkimMatcherV2;

use crate::config::Item;
#[cfg(test)]
use crate::config::OpenMode;
use crate::quick_launch_history::Ranking;

mod action;
mod alias_list;
mod aliases;
mod azure;
mod azure_attributes;
mod azure_entries;
mod azure_meta;
mod azure_new;
mod azure_scope;
mod azure_search;
mod azure_work_item_filter;
mod builtin;
mod calc;
mod index;
mod index_azure;
mod index_history;
mod learning;
mod path_entry;
mod prefix_list;
mod rank;
mod scoring;
mod search;
mod sections;
mod snapshot;
#[cfg(test)]
mod tests;
mod windows_settings;

pub use action::{Action, Operation};
pub use azure::{
    AzureCommand, AzureLiveRequest, PipelineFilter, PullRequestFilter, WorkItemFilter,
    WorkItemState, azure_command, azure_live_request,
};
pub(crate) use azure_attributes::{azure_attribute_completions, azure_attribute_notice};
pub(crate) use azure_entries::{
    azure_candidate_entry, azure_shortcut_entries, azure_suggest_entry,
};
pub use azure_meta::AzureMeta;
pub(crate) use azure_scope::{
    repository_matches_project, repository_matches_url, split_repository_query,
};
pub(crate) use builtin::builtin_command_entries;
pub use calc::calc_entry;
pub(crate) use index_azure::{AzureBuilt, build_azure};
pub(crate) use learning::learnable_query;
pub use path_entry::{
    common_prefix, dir_entry, dirs_matching, normalize_path_input, parent_path, path_entry,
    same_dir, split_dir_prefix,
};
pub use prefix_list::PREFIX_LIST_QUERY;
pub(crate) use prefix_list::prefix_list_entries;
#[cfg(test)]
pub(crate) use rank::search_entries;
pub(crate) use rank::{SearchOrder, try_refine_entries};
pub(crate) use scoring::highlight_ranges;
pub(crate) use snapshot::Snapshot;
pub use windows_settings::WINDOWS_SETTINGS_PREFIX;
pub(crate) use windows_settings::{windows_setting_entries, windows_setting_icon};

use azure::AzureIndexed;

/// Skim の matcher は内部キャッシュを持つ。キー入力のたびに作り直さず共有する。
static FUZZY_MATCHER: std::sync::LazyLock<SkimMatcherV2> =
    std::sync::LazyLock::new(SkimMatcherV2::default);

/// ブックマーク検索モードに入るプレフィックス (末尾の半角スペース込み)。
const BOOKMARK_PREFIX: &str = "b ";
/// ブラウザ履歴検索モードに入るプレフィックス (末尾の半角スペース込み)。
const HISTORY_PREFIX: &str = "h ";
/// Azure DevOps 検索モードに入るプレフィックス (末尾の半角スペース込み)。
pub const AZURE_DEVOPS_PREFIX: &str = "az ";
/// Open Windows 検索モードに入るプレフィックス (末尾の半角スペース込み)。
const WINDOW_PREFIX: &str = "w ";
/// Everything 検索モードに入るプレフィックス (末尾の半角スペース込み)。
///
/// Everything の検索は Win32 IPC を挟む非同期処理のため、他のプレフィックス
/// と違って `Index::search` の同期モデルには乗らない。判定だけここに置き、
/// クエリの発行と結果の保持は `quick_launch_window.rs` 側が持つ。
pub const EVERYTHING_PREFIX: &str = "f ";
/// アプリ検索モードに入るプレフィックス (末尾の半角スペース込み)。
const APPS_PREFIX: &str = "a ";
/// 現在開いているブラウザタブを検索するプレフィックス (末尾の半角スペース込み)。
pub const TABS_PREFIX: &str = "t ";
/// フォルダをターミナルで開く検索モードに入るプレフィックス (末尾の半角スペース込み)。
const TERMINAL_PREFIX: &str = "ps ";
/// フォルダを設定済みエディターで開く検索モードに入るプレフィックス (末尾の半角スペース込み)。
const EDITOR_PREFIX: &str = "ed ";
/// VS Code / Cursor の最近のワークスペース検索。
pub const WORKSPACE_PREFIX: &str = "vs ";
/// Claude Code を表示名付きで起動するコマンドのプレフィックス。
pub const CLAUDE_CODE_PREFIX: &str = "cc ";
/// フォルダを作業ディレクトリにして Codex CLI を起動する検索モードのプレフィックス
/// (末尾の半角スペース込み、FR-9.15.5)。
pub const CODEX_PREFIX: &str = "cx ";
/// Claude Code / Codex の過去セッションを検索して再開するプレフィックス
/// (末尾の半角スペース込み、FR-9.15.6)。
pub const AGENT_SESSIONS_PREFIX: &str = "cs ";
/// プロセス Kill 検索モードに入るプレフィックス (末尾の半角スペース込み、FR-9.15.2)。
pub const KILL_PROCESS_PREFIX: &str = "k ";
/// 付けた別名の一覧を出すプレフィックス (末尾の半角スペース込み、FR-9.30.1)。
pub const ALIAS_LIST_PREFIX: &str = "al ";
/// Web 検索モードに入るプレフィックス (FR-9.21)。
///
/// 他と違って末尾に半角スペースを含めない。`?? rust` と `??rust` の
/// どちらでも同じ検索語になるよう、残りを `trim` して扱うため
/// (PowerToys Run の `??` と同じ打ち心地に合わせる)。
pub const WEB_SEARCH_PREFIX: &str = "??";

/// 入力がいずれかのプレフィックスモードに入っていれば、表示用の短いラベルを返す。
/// 描画側 (`quick_launch_window.rs`) が検索窓にモードバッジを出すために使う。
pub fn prefix_badge(query: &str) -> Option<&'static str> {
    if query.starts_with(BOOKMARK_PREFIX) {
        Some("BOOKMARKS")
    } else if query.starts_with(HISTORY_PREFIX) {
        Some("HISTORY")
    } else if query.starts_with(AZURE_DEVOPS_PREFIX) {
        Some("AZURE DEVOPS")
    } else if query.starts_with(WINDOW_PREFIX) {
        Some("WINDOWS")
    } else if query.starts_with(APPS_PREFIX) {
        Some("APPS")
    } else if query.starts_with(TABS_PREFIX) {
        Some("TABS")
    } else if query.starts_with(TERMINAL_PREFIX) {
        Some("TERMINAL")
    } else if query.starts_with(WORKSPACE_PREFIX) {
        Some("WORKSPACES")
    } else if query.starts_with(EDITOR_PREFIX) {
        Some("EDITOR")
    } else if query.starts_with(CLAUDE_CODE_PREFIX) {
        Some("CLAUDE CODE")
    } else if query.starts_with(CODEX_PREFIX) {
        Some("CODEX")
    } else if query.starts_with(AGENT_SESSIONS_PREFIX) {
        Some("SESSIONS")
    } else if query.starts_with(EVERYTHING_PREFIX) {
        Some("FILES")
    } else if query.starts_with(KILL_PROCESS_PREFIX) {
        Some("KILL")
    } else if query.starts_with(WEB_SEARCH_PREFIX) {
        Some("WEB")
    } else if query.starts_with(WINDOWS_SETTINGS_PREFIX) {
        Some("SETTINGS")
    } else if query.starts_with(ALIAS_LIST_PREFIX) {
        Some("ALIASES")
    } else if query == PREFIX_LIST_QUERY {
        Some("PREFIXES")
    } else {
        None
    }
}

/// クエリからモードプレフィックス (`b `/`w `/`az pr ` 等) を除いた、
/// 実際にスコアリングへ渡る検索語を返す。`Index::search` の分岐と対象を
/// 揃えるためのもので、ハイライト表示 (`scoring::highlight_ranges`) が
/// 一致判定と同じ語を見るために使う。
pub fn effective_search_term(query: &str) -> &str {
    for prefix in [
        BOOKMARK_PREFIX,
        HISTORY_PREFIX,
        WINDOW_PREFIX,
        APPS_PREFIX,
        TABS_PREFIX,
        TERMINAL_PREFIX,
        EDITOR_PREFIX,
        WORKSPACE_PREFIX,
        CLAUDE_CODE_PREFIX,
        CODEX_PREFIX,
        AGENT_SESSIONS_PREFIX,
        KILL_PROCESS_PREFIX,
        WINDOWS_SETTINGS_PREFIX,
        ALIAS_LIST_PREFIX,
    ] {
        if let Some(rest) = query.strip_prefix(prefix) {
            return rest;
        }
    }
    if let Some((command, rest)) = azure_command(query) {
        let rest = if matches!(command, AzureCommand::PullRequests(_)) {
            split_repository_query(rest).1
        } else {
            rest
        };
        return azure_highlight_term(rest);
    }
    if let Some(rest) = query.strip_prefix(WEB_SEARCH_PREFIX) {
        return rest.trim();
    }
    query
}

/// `az` サブコマンド以降の検索語のうち、ハイライトに使う部分。
/// `#<番号>` の `#` は候補名に無く、そのままではハイライトが当たらない。
pub fn azure_highlight_term(rest: &str) -> &str {
    crate::azure_devops::exact_id_query(rest).unwrap_or(rest)
}

/// `cc <folder> [sessionname]` を Claude Code 起動候補へ変換する。
///
/// フォルダはフォルダ候補の選択 (`claude_code_folder_entries`) を経て確定済みの
/// 1 トークンなので、末尾の半角スペースだけで区切れる。そのぶんセッション名に
/// 空白は含められない。セッション名は省略でき、その場合は表示名を付けずに
/// 起動する。パスの存在確認は起動時まで遅延し、入力経路では文字列の切り分け
/// だけに留める。
pub(crate) fn claude_code_entry(query: &str) -> Option<Entry> {
    let rest = query.strip_prefix(CLAUDE_CODE_PREFIX)?;
    let (folder, session_name) = rest.rsplit_once(' ')?;
    let folder = folder.trim();
    if folder.is_empty() {
        return None;
    }
    let session_name = (!session_name.is_empty()).then(|| session_name.to_string());
    Some(Entry {
        azure: None,
        name: match &session_name {
            Some(session_name) => format!("Claude Code — {session_name}"),
            None => "Claude Code".to_string(),
        },
        breadcrumb: format!("Start in {folder}"),
        path: folder.to_string(),
        action: Action::OpenClaudeCode(session_name),
        branch: None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub breadcrumb: String,
    pub path: String,
    pub action: Action,
    /// showBranch が真の Folder 項目のみ。構築時にまとめて読む。
    pub branch: Option<String>,
    /// `az ` モードの Azure DevOps 候補だけが持つ種別・状態。
    pub azure: Option<AzureMeta>,
}

impl Entry {
    /// config へお気に入り登録できる候補なら `Item` へ変換する。
    ///
    /// ウィンドウ (`FocusWindow`) と URL (`OpenUrl`、`b ` で既に検索できる)
    /// は永続化する対象ではないので None を返す。`OpenWithDefaultHandler`
    /// は Everything の結果 (ファイル / フォルダ両方あり得る) なので、
    /// 実際のパスを見てどちらか判定する。
    pub fn to_item(&self) -> Option<Item> {
        let literal_path = || crate::config::escape_literal_path(&self.path);
        match &self.action {
            Action::OpenFolder(open) => Some(Item::Folder {
                name: self.name.clone(),
                path: literal_path(),
                open: Some(*open),
                icon: None,
                show_branch: false,
            }),
            Action::OpenWithDefaultHandler
                if self
                    .path
                    .trim_start()
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("shell:")) =>
            {
                Some(Item::Shell {
                    name: self.name.clone(),
                    target: self.path.clone(),
                })
            }
            Action::OpenWithDefaultHandler if std::path::Path::new(&self.path).is_dir() => {
                Some(Item::Folder {
                    name: self.name.clone(),
                    path: literal_path(),
                    open: None,
                    icon: None,
                    show_branch: false,
                })
            }
            Action::OpenWithDefaultHandler | Action::LaunchApp => Some(Item::File {
                name: self.name.clone(),
                path: literal_path(),
                icon: None,
            }),
            Action::FocusWindow(_)
            | Action::FocusAliasedWindow(_)
            | Action::FocusBrowserTab(_)
            | Action::OpenUrl(_)
            | Action::OpenInTerminal
            | Action::OpenInEditor(_)
            | Action::OpenEditorWorkspace(..)
            | Action::OpenClaudeCode(_)
            | Action::OpenCodex
            | Action::ResumeAgentSession(..)
            | Action::ReplaceQuery(_)
            | Action::AzureLiveWorkItemSearch { .. }
            | Action::AzureLivePullRequestSearch { .. }
            | Action::AzureLivePipelineSearch { .. }
            | Action::AzureOptimize
            | Action::OpenSettings
            | Action::OpenBookmarkEditor
            | Action::OpenHelp
            | Action::OpenTabSetupGuide
            | Action::OpenWindowsSetting
            // 検索語は毎回異なりうるので永続化しない (FR-9.21)
            | Action::WebSearch
            | Action::CopyResult
            | Action::MenuOperation(_)
            // プロセスは永続化する対象ではない (PID は再起動のたびに変わる)
            | Action::KillProcess(_) => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Index {
    /// config 由来の候補 (Recent/Frequent Folders を含まない)。
    /// `refresh_dynamic` が Recent/Frequent だけを組み直す際の元データ。
    pub(crate) config_entries: Vec<Entry>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) entries_lower: Vec<search::LowerKeys>,
    pub(crate) bookmarks: Vec<Entry>,
    pub(crate) bookmarks_lower: Vec<search::LowerKeys>,
    pub(crate) history: Vec<Entry>,
    pub(crate) history_lower: Vec<search::LowerKeys>,
    pub(crate) azure_enabled: bool,
    pub(crate) azure: Vec<AzureIndexed>,
    pub(crate) azure_shortcuts: Vec<Entry>,
    pub(crate) azure_new: azure_new::CreationMenu,
    pub(crate) azure_work_items: Vec<Entry>,
    pub(crate) azure_work_items_lower: Vec<search::LowerKeys>,
    pub(crate) windows: Vec<Entry>,
    pub(crate) windows_lower: Vec<search::LowerKeys>,
    pub(crate) apps: Vec<Entry>,
    pub(crate) apps_lower: Vec<search::LowerKeys>,
    pub(crate) tabs: Vec<Entry>,
    pub(crate) tabs_lower: Vec<search::LowerKeys>,
    /// `entries` のうちフォルダ (`Action::OpenFolder`) だけを `OpenInTerminal`
    /// へ差し替えた索引 (`ps ` プレフィックス、FR-9.15.1)。新規データソースは
    /// 持たず、`entries` の更新のたびに組み直す。
    pub(crate) terminal_folders: Vec<Entry>,
    pub(crate) terminal_folders_lower: Vec<search::LowerKeys>,
    /// `entries` のフォルダを設定済みエディターで開く候補へ差し替えた索引。
    pub(crate) editor_folders: Vec<Entry>,
    pub(crate) editor_folders_lower: Vec<search::LowerKeys>,
    /// `entries` のうちフォルダだけを `cc ` 用の `ReplaceQuery` へ差し替えた索引
    /// (FR-9.15.4)。選択するとセッション名の入力へ進めるよう検索欄を補完する。
    pub(crate) claude_code_folders: Vec<Entry>,
    pub(crate) claude_code_folders_lower: Vec<search::LowerKeys>,
    /// `entries` のフォルダを `OpenCodex` へ差し替えた索引 (`cx `、FR-9.15.5)。
    pub(crate) codex_folders: Vec<Entry>,
    pub(crate) codex_folders_lower: Vec<search::LowerKeys>,
    pub(crate) search_paths: bool,
    pub(crate) search_order: SearchOrder,
    /// 空欄の一覧に出す区分と順序 (FR-9.1.1)
    pub(crate) list_sections: Vec<crate::config::ListSection>,
    /// `az ` 直後に Recent 区分を出すか (FR-9.18.7)。
    pub(crate) azure_recent: bool,
    /// Web 検索 (`??`、FR-9.21) で使うエンジン。無効化時は `None`。
    /// 候補は入力から組み立てる 1 件だけなので、索引は持たない
    /// (生成は `quick_launch_window::search`)。
    pub(crate) web_search: Option<crate::web_search::Engine>,
    /// Windows 設定の固定候補 (`ws `、FR-9.29) を検索対象にするか。
    pub(crate) windows_settings: bool,
    pub(crate) ranking: Ranking,
    /// 候補の別名 (FR-9.30)。`ranking` と同じく構築時に読む。
    pub(crate) aliases: crate::quick_launch_aliases::Aliases,
    /// `?` で出す有効なプレフィックスの一覧 (FR-9.31)。
    pub(crate) prefix_list: Vec<Entry>,
    /// `Ctrl+K` の「エディターで開く」(FR-9.33) に使うコマンド。
    pub(crate) editor_command: String,
}

/// 実行中プロセスのスナップショットから `k ` の検索候補を作る (FR-9.15.2)。
///
/// キー入力のたびに `crate::process::list_processes()` を都度呼んで組み立てる
/// ため、`Index` にはキャッシュを持たせない (kill 直後の一覧を古いままに
/// しないため)。呼び出し側 (`quick_launch_window::search`) が生成し、
/// 検索は通常の `search_entries` に乗せる。
pub fn kill_process_entries() -> Vec<Entry> {
    let titles = crate::dynamic::window_titles_by_pid();
    let mut processes = crate::process::list_processes();
    // タスクマネージャーと同じく、ウィンドウを持つ「アプリ」を先頭に置く。
    // 同点時は並び順が効くので、空入力でも打鍵後でもアプリが上に出る
    processes.sort_by_cached_key(|process| {
        (
            !titles.contains_key(&process.identity.pid),
            process.name.to_lowercase(),
        )
    });
    processes
        .into_iter()
        .map(|process| Entry {
            azure: None,
            breadcrumb: match titles.get(&process.identity.pid) {
                Some(title) => format!("App: {title} — PID {}", process.identity.pid),
                None => format!("Background — PID {}", process.identity.pid),
            },
            // 行頭のアイコンを一覧取得時の実行ファイルから引く
            path: process.path,
            name: process.name,
            action: Action::KillProcess(process.identity),
            branch: None,
        })
        .collect()
}

/// 直近に読み取った過去セッションから `cs ` の検索候補を作る (FR-9.15.6)。
///
/// 読み取りは `agent_sessions::refresh_async` が Quick Launch の表示時に
/// 済ませており、ここではファイル I/O を行わない。
pub fn agent_session_entries(sessions: &[crate::agent_sessions::Session]) -> Vec<Entry> {
    let now = std::time::SystemTime::now();
    sessions
        .iter()
        .map(|session| Entry {
            azure: None,
            name: session.title.clone(),
            breadcrumb: format!(
                "{} — {}",
                session.agent.label(),
                crate::agent_sessions::age_label(session.modified, now)
            ),
            path: session.cwd.clone(),
            action: Action::ResumeAgentSession(session.agent, session.id.clone()),
            branch: None,
        })
        .collect()
}

/// URL (`scheme://host[:port]/path?query#fragment`) の比較用キーを返す。
/// scheme と host だけ小文字化し、path / query / fragment / userinfo の大文字小文字は保持する。
pub(crate) fn normalize_url_key(value: &str) -> Option<String> {
    let (scheme, rest) = value.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(host_end);
    let authority = match authority.rsplit_once('@') {
        Some((userinfo, host)) => format!("{userinfo}@{}", host.to_lowercase()),
        None => authority.to_lowercase(),
    };
    Some(format!("{}://{authority}{tail}", scheme.to_lowercase()))
}

/// `??` の検索語から Web 検索の確定候補を 1 件作る (FR-9.21)。
///
/// 索引を引かず入力だけから組み立てるため、`Index` ではなく
/// 呼び出し側 (`quick_launch_window::search`) が所有する。
pub fn web_search_entry(engine: crate::web_search::Engine, query: &str) -> Entry {
    let query = query.trim();
    Entry {
        azure: None,
        name: if query.is_empty() {
            engine.label().to_string()
        } else {
            query.to_string()
        },
        breadcrumb: format!("Search with {}", engine.label()),
        path: engine.url_for(query),
        action: Action::WebSearch,
        branch: None,
    }
}
