//! 候補を選んだときの動作。

use crate::config::OpenMode;

use super::{PipelineFilter, PullRequestFilter, WorkItemFilter};

/// `Ctrl+K` の一覧から選べる操作 (FR-9.33)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Run,
    NewWindow,
    ReuseWindow,
    Browse,
    RunElevated,
    CloseWindow,
    CopyPath,
    CopyBranch,
    Reveal,
    OpenInTerminal,
    OpenInEditor,
    AddToFavorites,
    SetAlias,
}

/// 検索結果を選んだときに行うアクション。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// フォルダを開く (新規ウィンドウ / 既存ウィンドウの再利用)。
    OpenFolder(OpenMode),
    /// 既に開いているウィンドウにフォーカスを移す。
    FocusWindow(isize),
    /// 別名を付けたウィンドウへ、HWND と識別子が一致するときだけ切り替える。
    FocusAliasedWindow(crate::window_instance::WindowInstance),
    /// Chrome / Edge の拡張へ、現在開いているタブの前面化を依頼する。
    FocusBrowserTab(crate::browser_tabs::TabTarget),
    /// 既定のブラウザで URL を開く。
    OpenUrl(String),
    /// Windows の既定ハンドラーでファイル / フォルダを開く (Everything 結果用)。
    /// `OpenFolder` と違い newWindow / reuse の区別を持たない。
    OpenWithDefaultHandler,
    /// スタートメニューのショートカットを起動する。
    LaunchApp,
    /// フォルダを Windows Terminal (PowerShell 7) でカレントディレクトリとして開く
    /// (`ps ` プレフィックス、FR-9.15.1)。newWindow / reuse の区別は持たない。
    OpenInTerminal,
    /// フォルダを設定済みエディターで開く (`ed ` プレフィックス)。
    OpenInEditor(String),
    /// 元のエディターにワークスペース URI を渡す。bool はファイルか。
    OpenEditorWorkspace(crate::editor_workspaces::Editor, String, bool),
    /// Claude Code を指定フォルダと表示名で起動する (`cc ` コマンド)。
    OpenClaudeCode(Option<String>),
    /// Codex CLI を指定フォルダで起動する (`cx ` プレフィックス、FR-9.15.5)。
    OpenCodex,
    /// Claude Code / Codex の過去セッションを作業フォルダ (`path`) で再開する
    /// (`cs ` プレフィックス、FR-9.15.6)。`String` はセッション id。
    ResumeAgentSession(crate::agent_sessions::Agent, String),
    /// 計算結果 (`path`) をクリップボードへコピーする (FR-9.32)。
    CopyResult,
    /// `Ctrl+K` の操作一覧の 1 行 (FR-9.33)。常駐部へは渡さない。
    MenuOperation(Operation),
    /// 検索欄へコマンドを補完する。候補の選択時に外部操作は行わない。
    ReplaceQuery(String),
    /// `az wit` のローカルキャッシュ検索で見つからなかったとき、明示的な
    /// 選択をトリガーに Azure DevOps へライブ全文検索を投げる。
    /// 属性 (`mine` / `bug` 等) は `filter` に持ち、取得した結果を絞る。
    AzureLiveWorkItemSearch {
        filter: WorkItemFilter,
        query: String,
    },
    /// `az pr` 等のローカルキャッシュ検索で見つからなかったとき、明示的な
    /// 選択をトリガーに、打ち切り期間を広げて PR を再取得する
    /// (Azure DevOps の PR API に全文検索は無いため、広く取ってから
    /// ローカルでキーワードフィルタする)。
    AzureLivePullRequestSearch {
        filter: PullRequestFilter,
        query: String,
    },
    /// Pipeline は永続キャッシュを持たないので、`az pipeline ` に入るたびに
    /// 明示的な選択をトリガーに Live 検索を投げる
    /// (`AzureLiveWorkItemSearch` / `AzureLivePullRequestSearch` と同じ形)。
    AzureLivePipelineSearch {
        filter: PipelineFilter,
        query: String,
    },
    /// `az optimize`（`suggest` / `rank` でも入れる）— 直近アクティビティから
    /// 優先 Project / Iteration を自動更新する。
    AzureOptimize,
    /// waypoint 自身の設定画面 (`waypoint-settings.exe`) を開く (FR-9.20)。
    OpenSettings,
    /// Edge のお気に入り編集画面 (`waypoint-settings.exe --bookmarks`) を開く (FR-9.28)。
    OpenBookmarkEditor,
    /// waypoint の機能一覧ページ (`help\index.html`) を開く (FR-9.22)。
    OpenHelp,
    /// タブ拡張の導入案内 (`browser-tabs\setup.html`) を開く (FR-9.17.1)。
    OpenTabSetupGuide,
    /// 設定した検索エンジンの検索 URL を既定ブラウザで開く
    /// (`??` プレフィックス、FR-9.21)。URL は `path` に組み立て済み。
    WebSearch,
    /// Windows の設定ページ・旧コントロールパネルを開く (`ws `、FR-9.29)。
    /// 開く対象は `path` (`ms-settings:` URI か `<実行ファイル> <引数>`)。
    OpenWindowsSetting,
    /// 選択したプロセスを確認なしで即時終了する (`k ` プレフィックス、FR-9.15.2)。
    KillProcess(crate::process::ProcessIdentity),
}

impl Action {
    pub(crate) fn window_handle(&self) -> Option<isize> {
        match self {
            Self::FocusWindow(hwnd) => Some(*hwnd),
            Self::FocusAliasedWindow(instance) => Some(instance.hwnd),
            _ => None,
        }
    }

    pub(crate) fn is_stale_window_alias(&self) -> bool {
        matches!(self, Self::FocusAliasedWindow(instance) if !instance.is_current())
    }
}
