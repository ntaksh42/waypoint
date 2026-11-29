//! `?` で出すプレフィックスの一覧 (FR-9.31)。

use crate::config::QuickLaunchSettings;

use super::{Action, Entry};

/// 一覧を出す入力。
pub const PREFIX_LIST_QUERY: &str = "?";

/// 有効なプレフィックスを仕様書の表の順で返す。選ぶと入力欄がそのプレフィックスになる。
pub(crate) fn prefix_list_entries(settings: &QuickLaunchSettings) -> Vec<Entry> {
    [
        (
            "b ",
            "Chrome / Edge bookmarks",
            "open in browser",
            settings.include_bookmarks,
        ),
        (
            "h ",
            "Browser history and recent Office files",
            "open",
            settings.include_browser_history,
        ),
        ("t ", "Open browser tabs", "switch to tab", true),
        ("a ", "Start menu apps", "launch", settings.include_apps),
        (
            "w ",
            "Open windows",
            "switch to window",
            settings.include_open_windows,
        ),
        ("k ", "Running processes", "kill without confirmation", true),
        ("ps ", "Folders", "open in PowerShell", true),
        ("ed ", "Folders", "open in editor", true),
        ("cc ", "Folders", "start Claude Code", true),
        ("cx ", "Folders", "start Codex CLI", true),
        ("cs ", "Claude Code / Codex sessions", "resume", true),
        (
            "vs ",
            "VS Code / Cursor recent workspaces",
            "open in that editor",
            settings.include_editor_workspaces,
        ),
        (
            "ws ",
            "Windows settings",
            "open",
            settings.include_windows_settings,
        ),
        (
            "f ",
            "Everything file search",
            "open",
            settings.include_everything,
        ),
        (
            "??",
            "Web search",
            "open results",
            settings.include_web_search,
        ),
        ("al ", "Your aliases", "run", true),
        (
            "az ",
            "Azure DevOps",
            "open web page",
            settings.azure_devops.enabled,
        ),
    ]
    .into_iter()
    .filter(|(.., enabled)| *enabled)
    .map(|(prefix, target, verb, _)| Entry {
        azure: None,
        name: format!("{}  {target}", prefix.trim_end()),
        breadcrumb: format!("Enter: {verb}"),
        path: String::new(),
        action: Action::ReplaceQuery(prefix.to_string()),
        branch: None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queries(settings: &QuickLaunchSettings) -> Vec<String> {
        prefix_list_entries(settings)
            .into_iter()
            .filter_map(|entry| match entry.action {
                Action::ReplaceQuery(query) => Some(query),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn disabled_prefixes_are_hidden() {
        let mut settings = QuickLaunchSettings::default();
        assert!(queries(&settings).contains(&"b ".to_string()));
        settings.include_bookmarks = false;
        settings.include_web_search = false;
        settings.azure_devops.enabled = false;
        let queries = queries(&settings);
        for hidden in ["b ", "??", "az "] {
            assert!(!queries.contains(&hidden.to_string()), "{hidden}");
        }
        assert!(queries.contains(&"k ".to_string()));
    }

    #[test]
    fn every_listed_prefix_has_a_mode_badge() {
        let mut settings = QuickLaunchSettings::default();
        settings.azure_devops.enabled = true;
        for query in queries(&settings) {
            assert!(super::super::prefix_badge(&query).is_some(), "{query}");
        }
    }
}
