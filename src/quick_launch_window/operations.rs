//! 候補の種別ごとに使える操作 (FR-9.33)。Win32 に触らない。

use super::badge::action_verb;
use crate::config::OpenMode;
use crate::quick_launch::{Action, Entry, Operation, normalize_path_input};

/// 一覧の 1 行: 操作、表示名、同じ操作を直接呼ぶキー (無ければ空)。
pub(super) type MenuItem = (Operation, &'static str, &'static str);

const COPY_PATH: MenuItem = (Operation::CopyPath, "Copy path", "Ctrl+C");
const REVEAL: MenuItem = (Operation::Reveal, "Show in Explorer", "Ctrl+E");
const FAVORITE: MenuItem = (
    Operation::AddToFavorites,
    "Add to favorites",
    "Ctrl+Shift+Enter",
);

/// `shell:` で始まる仮想シェル項目か (実ファイル・実行ファイルを持たない)。
pub(super) fn is_shell_target(path: &str) -> bool {
    path.trim_start()
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("shell:"))
}

/// 管理者権限で実行できる候補か (FR-9.8.4, #308)。
pub(super) fn is_elevatable_entry(entry: &Entry) -> bool {
    super::input::is_elevatable(&entry.action) && !is_shell_target(&entry.path)
}

/// エクスプローラーで場所を開ける (ファイルシステム上のパスを持つ) 候補か (#307, #308)。
pub(super) fn is_revealable(entry: &Entry) -> bool {
    if entry.path.is_empty() || is_shell_target(&entry.path) {
        return false;
    }
    match &entry.action {
        Action::OpenFolder(_)
        | Action::OpenWithDefaultHandler
        | Action::LaunchApp
        | Action::OpenInTerminal
        | Action::OpenInEditor(_)
        | Action::OpenClaudeCode(_)
        | Action::OpenCodex
        | Action::ResumeAgentSession(..)
        | Action::ReplaceQuery(_) => true,
        Action::OpenEditorWorkspace(_, uri, _) => !uri.starts_with("vscode-remote://"),
        Action::FocusWindow(_)
        | Action::FocusAliasedWindow(_)
        | Action::FocusBrowserTab(_)
        | Action::OpenUrl(_)
        | Action::CopyResult
        | Action::MenuOperation(_)
        | Action::AzureLiveWorkItemSearch { .. }
        | Action::AzureLivePullRequestSearch { .. }
        | Action::AzureLivePipelineSearch { .. }
        | Action::AzureOptimize
        | Action::OpenSettings
        | Action::OpenBookmarkEditor
        | Action::OpenHelp
        | Action::OpenTabSetupGuide
        | Action::WebSearch
        | Action::OpenWindowsSetting
        | Action::KillProcess(_) => false,
    }
}

/// `entry` に使える操作を並べる順に返す。先頭は Enter と同じ操作。
///
/// `can_browse` は `Tab` でフォルダの中へ潜れる入力か (プレフィックスや
/// パス入力の中では `Tab` が別の意味になる)。
pub(super) fn operations(entry: &Entry, can_browse: bool) -> Vec<MenuItem> {
    let verb = action_verb(&entry.action)
        .trim_end_matches('\u{21B5}')
        .trim_end();
    let mut items = vec![(Operation::Run, verb, "Enter")];
    let has_path = !entry.path.is_empty();
    let revealable = is_revealable(entry);
    match &entry.action {
        Action::OpenFolder(_) => {
            items.extend([
                (Operation::NewWindow, "Open in new window", "Shift+Enter"),
                (
                    Operation::ReuseWindow,
                    "Open in origin window",
                    "Ctrl+Enter",
                ),
            ]);
            if can_browse && normalize_path_input(&entry.path).is_some() {
                items.push((Operation::Browse, "Browse into", "Tab"));
            }
            items.push(COPY_PATH);
            if revealable {
                items.push(REVEAL);
            }
            items.extend([
                (Operation::OpenInTerminal, "Open in PowerShell", ""),
                (Operation::OpenInEditor, "Open in editor", ""),
            ]);
            if !is_shell_target(&entry.path) {
                items.push(FAVORITE);
            }
        }
        Action::LaunchApp | Action::OpenWithDefaultHandler => {
            if is_elevatable_entry(entry) {
                items.push((
                    Operation::RunElevated,
                    "Run as administrator",
                    "Ctrl+Alt+Enter",
                ));
            }
            items.push(COPY_PATH);
            if revealable {
                items.push(REVEAL);
            }
            if !is_shell_target(&entry.path) {
                items.push(FAVORITE);
            }
        }
        Action::FocusWindow(_) | Action::FocusAliasedWindow(_) => {
            items.push((Operation::CloseWindow, "Close window", "Ctrl+W"));
        }
        Action::FocusBrowserTab(_) | Action::OpenUrl(_) => {
            if has_path {
                items.push((Operation::CopyPath, "Copy URL", "Ctrl+C"));
            }
            if entry.branch.is_some() {
                items.push((Operation::CopyBranch, "Copy branch", "Ctrl+Shift+C"));
            }
        }
        Action::OpenEditorWorkspace(_, uri, _) if uri.starts_with("vscode-remote://") => {
            items.push((Operation::CopyPath, "Copy URI", "Ctrl+C"));
        }
        Action::OpenInTerminal
        | Action::OpenInEditor(_)
        | Action::OpenEditorWorkspace(..)
        | Action::OpenClaudeCode(_)
        | Action::OpenCodex
        | Action::ResumeAgentSession(..)
        | Action::ReplaceQuery(_)
            if has_path =>
        {
            items.push(COPY_PATH);
            if revealable {
                items.push(REVEAL);
            }
        }
        _ => {}
    }
    if crate::quick_launch_aliases::Aliases::supports(entry) {
        items.push((Operation::SetAlias, "Set alias", "F2"));
    }
    items
}

/// 開き方や起動先を差し替えて実行する操作なら、差し替え後の action を返す。
pub(super) fn replaced_action(operation: Operation, editor_command: &str) -> Option<Action> {
    match operation {
        Operation::NewWindow => Some(Action::OpenFolder(OpenMode::NewWindow)),
        Operation::ReuseWindow => Some(Action::OpenFolder(OpenMode::Reuse)),
        Operation::OpenInTerminal => Some(Action::OpenInTerminal),
        Operation::OpenInEditor => Some(Action::OpenInEditor(editor_command.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_is_offered_only_for_an_absolute_folder_path() {
        let mut entry = Entry {
            name: "Folder".into(),
            path: r"C:relative".into(),
            breadcrumb: String::new(),
            action: Action::OpenFolder(OpenMode::Reuse),
            branch: None,
            azure: None,
        };
        let has_browse = |entry: &Entry| {
            operations(entry, true)
                .iter()
                .any(|(operation, ..)| *operation == Operation::Browse)
        };

        assert!(!has_browse(&entry));
        entry.path = r"C:\absolute".into();
        assert!(has_browse(&entry));
    }
}
