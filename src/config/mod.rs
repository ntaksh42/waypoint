//! 設定ファイルの読み書きと変数展開。
//!
//! 設定は `%APPDATA%\waypoint\config.json` に置く単一 JSON。
//! 手編集を想定するため、項目順を保つ (serde_json の preserve_order) 。

mod atomic;
mod azure_optimization;
mod defaults;
mod expand;
mod favorite;
mod item;
mod prune;
mod search_ranking;
#[cfg(test)]
mod tests;
mod write_lock;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(crate) use atomic::write_atomic;
use atomic::{replace_atomic, write_synced};

pub(crate) use azure_optimization::save_azure_optimization;
use defaults::default_config;
pub use defaults::my_special_folders_item;
pub(crate) use expand::escape_literal_path;
pub use expand::expand;
pub(crate) use favorite::save_favorite;
pub use item::{Item, OpenMode};
pub(crate) use prune::save_pruned_config;
pub use prune::{find_missing, pruned_message};
pub use search_ranking::{ListSection, SearchRanking, SearchSource};

/// 検索画面を出すモニター (FR-9.12.1)。モニター内の位置は常に中央で、
/// 絶対座標は持たない (解像度・モニター構成の変更で画面外へ出るため)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MonitorChoice {
    #[default]
    Primary,
    Cursor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickLaunchSettings {
    #[serde(default = "default_quick_launch_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_true")]
    pub include_recent_folders: bool,
    #[serde(default = "default_true")]
    pub include_frequent_folders: bool,
    #[serde(default = "default_true")]
    pub include_open_windows: bool,
    #[serde(default = "default_true")]
    pub include_bookmarks: bool,
    #[serde(default = "default_true")]
    pub include_browser_history: bool,
    #[serde(default = "default_true")]
    pub include_apps: bool,
    #[serde(default = "default_true")]
    pub include_editor_workspaces: bool,
    #[serde(default)]
    pub azure_devops: AzureDevOpsSettings,
    /// `az ` 直後に「最近開いた Azure 項目」を出す (FR-9.18.7)
    #[serde(default = "default_true")]
    pub include_azure_recent: bool,
    /// Everything 連携 (FR-9.16)。Everything 未起動時は 0 件扱いで
    /// エラーにならないため、他のプレフィックス機能と同様に既定はオン
    #[serde(default = "default_true")]
    pub include_everything: bool,
    #[serde(default)]
    pub search_paths: bool,
    #[serde(default)]
    pub search_ranking: SearchRanking,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_source_order: Vec<SearchSource>,
    /// 空欄の一覧に出す区分と順序 (FR-9.1.1)
    #[serde(default = "search_ranking::default_list_sections")]
    pub list_sections: Vec<ListSection>,
    /// Web 検索 (`??` プレフィックス、FR-9.21)。サジェストを取得せず
    /// ネットワークにも触れないため、既定はオン
    #[serde(default = "default_true")]
    pub include_web_search: bool,
    /// Windows 設定の固定候補 (`ws `、FR-9.29)。静的な表だけで I/O を伴わない
    #[serde(default = "default_true")]
    pub include_windows_settings: bool,
    #[serde(default)]
    pub web_search_engine: crate::web_search::Engine,
    /// `ed ` プレフィックスでフォルダを開くエディターの実行ファイル。
    #[serde(default = "default_editor_command")]
    pub editor_command: String,
    #[serde(default = "default_visible_results")]
    pub visible_results: usize,
    /// 検索画面を出すモニター (FR-9.12.1)
    #[serde(default)]
    pub monitor: MonitorChoice,
}

impl Default for QuickLaunchSettings {
    fn default() -> Self {
        Self {
            hotkey: default_quick_launch_hotkey(),
            include_recent_folders: true,
            include_frequent_folders: true,
            include_open_windows: true,
            include_bookmarks: true,
            include_browser_history: true,
            include_apps: true,
            include_editor_workspaces: true,
            azure_devops: AzureDevOpsSettings::default(),
            include_azure_recent: true,
            include_everything: true,
            search_paths: false,
            search_ranking: SearchRanking::default(),
            search_source_order: Vec::new(),
            list_sections: search_ranking::default_list_sections(),
            include_web_search: true,
            include_windows_settings: true,
            web_search_engine: crate::web_search::Engine::default(),
            editor_command: default_editor_command(),
            visible_results: default_visible_results(),
            monitor: MonitorChoice::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AzureDevOpsSettings {
    /// 監視プロジェクトが空なら同期も検索も起きないので、既定で有効にしておく。
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub projects: Vec<AzureDevOpsProject>,
}

impl Default for AzureDevOpsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            projects: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AzureDevOpsProject {
    /// 組織名・プロジェクト名が欠けた項目は `valid_project` が同期・検索から
    /// 外すので、既定値で読み飛ばす。必須扱いにすると 1 件の不正な項目
    /// (設定画面の Import 等) で config 全体のパースが失敗し、`.bak` 退避と
    /// 再シードでフォルダ登録ごと初期化されてしまう。
    #[serde(default)]
    pub organization: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub priority: u32,
    /// PR を同期・検索対象にするか。既存設定との互換性のため既定は有効。
    #[serde(default = "default_true")]
    pub include_pull_requests: bool,
    /// Pipeline を同期・検索対象にするか。既存設定との互換性のため既定は有効。
    #[serde(default = "default_true")]
    pub include_pipelines: bool,
    /// Work Item のオンライン検索対象にするか。既存設定との互換性のため既定は有効。
    #[serde(default = "default_true")]
    pub include_work_items: bool,
    /// 興味のある Area Path (WIQL の `UNDER` 条件に使う)。空なら絞り込まずプロジェクト全体を対象にする。
    #[serde(default)]
    pub interest_areas: Vec<String>,
    /// `az optimize` が直近の作業から選んだ Iteration Path。空なら Iteration では絞り込まない。
    #[serde(default)]
    pub interest_iterations: Vec<String>,
    /// PR を絞り込むリポジトリ名。空なら絞り込まずプロジェクト全体 (全リポジトリ) を対象にする。
    #[serde(default)]
    pub interest_repositories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub quick_launch: QuickLaunchSettings,
    #[serde(default)]
    pub start_with_windows: bool,
    /// 存在しなくなった `folder` / `file` 項目を自動で削除するか (FR-7.8)
    #[serde(default = "default_true")]
    pub prune_missing_items: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            quick_launch: QuickLaunchSettings::default(),
            start_with_windows: false,
            prune_missing_items: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub items: Vec<Item>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: default_version(),
            variables: BTreeMap::new(),
            settings: Settings::default(),
            items: Vec::new(),
        }
    }
}

impl Config {
    /// ルートメニューの末尾へ項目を追加する。同じパス (大文字小文字を
    /// 区別しない) を持つ項目がメニュー階層のどこかに既にあれば何もしない
    /// (Quick Launch からの登録で重複を作らないため)。
    /// 追加した場合は true を返す。
    pub fn add_item_if_new(&mut self, item: Item) -> bool {
        if item_path(&item).is_some_and(|path| {
            let key = favorite_path_key(path, &self.variables);
            contains_path(&self.items, &key, &self.variables)
        }) {
            return false;
        }
        self.items.push(item);
        true
    }
}

fn item_path(item: &Item) -> Option<&str> {
    match item {
        Item::Folder { path, .. } | Item::File { path, .. } => Some(path),
        _ => None,
    }
}

fn favorite_path_key(path: &str, variables: &BTreeMap<String, String>) -> (String, bool) {
    // 展開できなかった古い項目で、同じ実パスの登録を妨げない。
    let expanded = expand(path, variables);
    (
        normalize_favorite_path(expanded.as_deref().unwrap_or(path)),
        expanded.is_some(),
    )
}

/// 区切り文字を `\` に揃え、ルート (`C:\` や `\\server\share\`) 以外の末尾区切りを落とす。
fn normalize_favorite_path(path: &str) -> String {
    let mut normalized = path.replace('/', "\\").to_lowercase();
    let min_len = root_prefix_len(&normalized);
    while normalized.len() > min_len && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized
}

fn root_prefix_len(lower_backslash: &str) -> usize {
    let bytes = lower_backslash.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return 3;
    }
    if let Some(rest) = lower_backslash.strip_prefix("\\\\") {
        let mut parts = rest.splitn(3, '\\');
        if let (Some(server), Some(share)) = (parts.next(), parts.next())
            && !server.is_empty()
            && !share.is_empty()
        {
            let share_end = 2 + server.len() + 1 + share.len();
            return if bytes.get(share_end) == Some(&b'\\') {
                share_end + 1
            } else {
                share_end
            };
        }
    }
    1
}

fn contains_path(
    items: &[Item],
    key: &(String, bool),
    variables: &BTreeMap<String, String>,
) -> bool {
    items.iter().any(|item| match item {
        Item::Folder { path: p, .. } | Item::File { path: p, .. } => {
            favorite_path_key(p, variables) == *key
        }
        Item::Submenu { items, .. } => contains_path(items, key, variables),
        _ => false,
    })
}

fn default_true() -> bool {
    true
}
fn default_version() -> u32 {
    1
}
fn default_quick_launch_hotkey() -> String {
    "Alt+Space".to_string()
}

fn default_editor_command() -> String {
    "code".to_string()
}

fn default_visible_results() -> usize {
    12
}
/// 設定ファイルのパス。`%APPDATA%\waypoint\config.json`
pub fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("waypoint").join("config.json"))
}

/// 環境非依存な設定 (`Settings`) だけを複製する先。`%APPDATA%\waypoint\shared.json`
///
/// Git やクラウド同期フォルダへユーザー自身が置くことで、複数マシン間の
/// 設定持ち出しに使う (FR-7.7)。waypoint は同期処理そのものは行わない。
pub fn shared_settings_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("waypoint").join("shared.json"))
}

/// 読み込み結果。パース失敗でもアプリは起動する (FR-7.4) 。
pub enum LoadOutcome {
    Loaded(Config),
    /// 設定ファイルが無いので既定を生成した。
    Created(Config),
    /// パースに失敗した。空メニューで起動し、元ファイルは上書きしない。
    Failed(String),
}

/// 設定を読み込む。無ければ既定を書き出す (FR-7.2) 。
pub fn load() -> LoadOutcome {
    let Some(path) = config_path() else {
        return LoadOutcome::Failed("APPDATA を解決できない".to_string());
    };
    load_at(&path)
}

fn load_at(path: &Path) -> LoadOutcome {
    let shared_path = path.with_file_name("shared.json");
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // `write_atomic` は「.bak へ退避 → tmp を本配置へ rename」の 2 段階。
            // 前者が終わった直後にクラッシュ/電源断すると config.json が消え、
            // ここで無条件にデフォルトへ再シードするとユーザー設定が丸ごと
            // 失われる。.bak.json が残っていればまずそちらを試す
            let bak = path.with_extension("bak.json");
            if let Ok(text) = std::fs::read_to_string(&bak)
                && let Ok(mut cfg) = parse_json::<Config>(&text)
            {
                crate::panic_log::record(
                    "config.json が見つからず .bak.json から復元した (中断された保存の可能性)",
                );
                apply_shared_settings(&mut cfg, &shared_path);
                return LoadOutcome::Loaded(cfg);
            }
            // 別 PC から持ち込んだ共有設定は取り込むだけで、元のファイルを残す。
            let mut cfg = default_config();
            apply_shared_settings(&mut cfg, &shared_path);
            match save_at(path, &cfg, true) {
                Ok(()) => return LoadOutcome::Created(cfg),
                // 先に設定画面が作成した場合は、作成済みの設定を読む。
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return LoadOutcome::Failed(format!("既定設定の書き出しに失敗: {e}")),
            }
        }
        Err(e) => return LoadOutcome::Failed(format!("config.json を確認できない: {e}")),
    }

    match std::fs::read_to_string(path) {
        Ok(text) => match parse_json::<Config>(&text) {
            Ok(mut cfg) => {
                apply_shared_settings(&mut cfg, &shared_path);
                LoadOutcome::Loaded(cfg)
            }
            // 壊れた設定を上書きしないよう、ここでは書き込まない (FR-7.4)
            Err(e) => LoadOutcome::Failed(format!("config.json の解析に失敗: {e}")),
        },
        Err(e) => LoadOutcome::Failed(format!("config.json を読めない: {e}")),
    }
}

/// `shared.json` が存在すればその `settings` で上書きする (FR-7.7)。
/// 無い、またはパースできない場合は `config.json` 側の設定をそのまま使う。
fn apply_shared_settings(cfg: &mut Config, path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    merge_shared_settings_text(cfg, &text);
}

/// `apply_shared_settings` からパス解決を切り離した本体。
/// テキストが `Settings` としてパースできれば `cfg.settings` を差し替える。
fn merge_shared_settings_text(cfg: &mut Config, text: &str) {
    if let Ok(settings) = parse_json::<Settings>(text) {
        cfg.settings = settings;
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    // Windows のエディターが付ける UTF-8 BOM を、設定画面と同じように読み飛ばす。
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// 設定を保存する。temp に書いてから置換し、途中状態を残さない (FR-7.3) 。
///
/// 環境非依存な `settings` は `shared.json` へも複製書き出しする (FR-7.7)。
/// こちらの失敗は致命的ではないため、`config.json` の保存が成功していれば
/// エラーにしない (ログにのみ残す)。
pub fn save(cfg: &Config) -> std::io::Result<()> {
    let Some(path) = config_path() else {
        return Err(std::io::Error::other("APPDATA を解決できない"));
    };
    save_at(&path, cfg, false)
}

fn save_at(path: &Path, cfg: &Config, initializing: bool) -> std::io::Result<()> {
    let _write = write_lock::ConfigWriteLock::acquire(path)?;
    if initializing {
        match std::fs::symlink_metadata(path) {
            Ok(_) => return Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // 手編集するので整形して書く。日本語はエスケープされない (serde_json の既定)
    let text = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    write_atomic(path, &text)?;

    let shared_path = path.with_file_name("shared.json");
    if (!initializing
        || std::fs::symlink_metadata(&shared_path)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
        && let Err(e) = save_shared_settings(&shared_path, &cfg.settings)
    {
        crate::panic_log::record(&format!("shared.json の書き出しに失敗: {e}"));
    }
    Ok(())
}

fn save_shared_settings(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    write_atomic(path, &text)
}

/// 変数を解決できない項目を洗い出す (FR-5.4) 。
///
/// 返すのは (項目名, 展開前のパス) 。メニューではグレー表示になるだけで
/// 理由が分からないため、起動時にログへ残すのに使う。
pub fn unresolved_items(config: &Config) -> Vec<(String, String)> {
    let mut found = Vec::new();
    collect_unresolved(&config.items, &config.variables, &mut found);
    found
}

fn collect_unresolved(
    items: &[Item],
    vars: &BTreeMap<String, String>,
    found: &mut Vec<(String, String)>,
) {
    for item in items {
        match item {
            Item::Folder { name, path, .. } | Item::File { name, path, .. }
                if expand(path, vars).is_none() =>
            {
                found.push((name.clone(), path.clone()));
            }
            Item::Submenu { items, .. } => collect_unresolved(items, vars, found),
            _ => {}
        }
    }
}
