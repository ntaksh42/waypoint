//! モードバッジ・種別色の判定。

use windows::Win32::Foundation::COLORREF;

use super::azure_marker::marker_for;
use super::azure_tile::AzureTile;
use super::row_parts::TagStyle;
use super::{
    ACCENT, APP_TAG_COLORS, FOLDER_TAG_COLORS, KILL_TAG_COLORS, LINK_TAG_COLORS, PR_TAG_COLORS,
    TAB_TAG_COLORS, WINDOW_TAG_COLORS, rgb,
};
use std::borrow::Cow;

use crate::azure_devops::{Kind, WorkItemTypeStyle};
use crate::quick_launch::{Action, Entry};

/// モードバッジの背景色。プレフィックスごとに見分けは付けるが、
/// 彩度・明度は揃えた寒色2トーンに統一し、原色の乱立を避ける。
pub(super) fn badge_color(badge: &str) -> COLORREF {
    match badge {
        "WINDOWS" | "APPS" | "TERMINAL" | "CLAUDE CODE" | "CODEX" | "SESSIONS" => {
            rgb(143, 168, 118)
        } // 緑寄りの寒色
        "BOOKMARKS" | "HISTORY" | "FILES" | "TABS" | "AZURE DEVOPS" | "WEB" => rgb(95, 157, 176), // 青寄りの寒色
        // kill は確認なしの即時破壊操作 (FR-9.15.2) なので、誤入力に気付けるよう
        // 他プレフィックスの寒色2トーンと区別できる警告色にする
        "KILL" => rgb(196, 92, 80),
        _ => ACCENT,
    }
}

pub(super) fn shows_live_search_hint(badge: Option<&str>) -> bool {
    badge == Some("AZURE DEVOPS")
}

/// 候補行の右端に出す種別タグ。アイコンだけでは見分けにくい
/// (フォルダ・ファイル・URL がどれも似た見た目になる) ため、文字で補う。
/// Azure DevOps 候補はメタデータを使い、`az ` の作成候補は URL から判定する。
pub(super) fn entry_tag(entry: &Entry, badge: Option<&str>) -> CandidateTag {
    if let Some(meta) = &entry.azure {
        return azure_kind_tag(meta.kind);
    }
    action_tag(&entry.action, badge, &entry.path)
}

pub(super) fn action_tag(action: &Action, badge: Option<&str>, path: &str) -> CandidateTag {
    if let Some(kind) = azure_icon_kind(badge, path) {
        return azure_kind_tag(kind);
    }
    match action {
        Action::OpenFolder(_) => tag("Folder", FOLDER_TAG_COLORS),
        Action::FocusWindow(_) | Action::FocusAliasedWindow(_) => tag("Window", WINDOW_TAG_COLORS),
        Action::FocusBrowserTab(_) => tag("Tab", TAB_TAG_COLORS),
        Action::OpenUrl(_) => tag("Link", LINK_TAG_COLORS),
        Action::OpenWithDefaultHandler => tag("File", (rgb(220, 170, 119), DARK_TAG_TEXT)),
        Action::LaunchApp => tag("App", APP_TAG_COLORS),
        Action::OpenWindowsSetting => tag("Setting", (rgb(39, 104, 137), LIGHT_TAG_TEXT)),
        Action::OpenInTerminal => tag("Terminal", (rgb(74, 204, 125), DARK_TAG_TEXT)),
        Action::OpenInEditor(_) => tag("Editor", (rgb(88, 71, 166), LIGHT_TAG_TEXT)),
        Action::OpenEditorWorkspace(_, uri, _) if uri.starts_with("vscode-remote://") => {
            tag("Remote", (rgb(37, 107, 123), LIGHT_TAG_TEXT))
        }
        Action::OpenEditorWorkspace(..) => tag("Workspace", (rgb(163, 139, 225), DARK_TAG_TEXT)),
        Action::OpenClaudeCode(_)
        | Action::ResumeAgentSession(crate::agent_sessions::Agent::ClaudeCode, _) => {
            tag("Claude Code", (rgb(219, 136, 95), DARK_TAG_TEXT))
        }
        Action::OpenCodex | Action::ResumeAgentSession(crate::agent_sessions::Agent::Codex, _) => {
            tag("Codex", (rgb(25, 108, 96), LIGHT_TAG_TEXT))
        }
        // cc のフォルダ候補は path を持つ ReplaceQuery。
        Action::ReplaceQuery(_) if !path.is_empty() => tag("Folder", FOLDER_TAG_COLORS),
        Action::ReplaceQuery(_)
        | Action::AzureOptimize
        | Action::OpenSettings
        | Action::OpenBookmarkEditor
        | Action::OpenHelp
        | Action::OpenTabSetupGuide => tag("Command", COMMAND_TAG_COLORS),
        Action::CopyResult => tag("Calc", COMMAND_TAG_COLORS),
        Action::MenuOperation(_) => tag("Action", COMMAND_TAG_COLORS),
        Action::AzureLiveWorkItemSearch { .. }
        | Action::AzureLivePullRequestSearch { .. }
        | Action::AzureLivePipelineSearch { .. } => {
            tag("Search", (rgb(124, 187, 220), DARK_TAG_TEXT))
        }
        Action::WebSearch => tag("Web", (rgb(23, 119, 136), LIGHT_TAG_TEXT)),
        Action::KillProcess(_) => tag("Kill", KILL_TAG_COLORS),
    }
}

pub(super) type CandidateTag = (&'static str, TagStyle);

const LIGHT_TAG_TEXT: COLORREF = rgb(255, 255, 255);
const DARK_TAG_TEXT: COLORREF = rgb(26, 33, 40);
const COMMAND_TAG_COLORS: (COLORREF, COLORREF) = (rgb(140, 176, 114), DARK_TAG_TEXT);

fn tag(label: &'static str, (fill, text): (COLORREF, COLORREF)) -> CandidateTag {
    (
        label,
        TagStyle {
            fill,
            border: fill,
            text,
        },
    )
}

/// 操作ヒント帯に出す、Enter で起きることの説明。
pub(super) fn action_verb(action: &Action) -> &'static str {
    match action {
        Action::FocusWindow(_) | Action::FocusAliasedWindow(_) | Action::FocusBrowserTab(_) => {
            "Switch \u{21B5}"
        }
        Action::ReplaceQuery(_) => "Complete \u{21B5}",
        Action::AzureLiveWorkItemSearch { .. }
        | Action::AzureLivePullRequestSearch { .. }
        | Action::AzureLivePipelineSearch { .. }
        | Action::WebSearch => "Search \u{21B5}",
        Action::AzureOptimize | Action::MenuOperation(_) => "Run \u{21B5}",
        Action::CopyResult => "Copy \u{21B5}",
        Action::LaunchApp | Action::OpenClaudeCode(_) | Action::OpenCodex => "Launch \u{21B5}",
        Action::KillProcess(_) => "Kill \u{21B5}",
        Action::ResumeAgentSession(..) => "Resume \u{21B5}",
        Action::OpenFolder(_)
        | Action::OpenUrl(_)
        | Action::OpenWithDefaultHandler
        | Action::OpenInTerminal
        | Action::OpenInEditor(_)
        | Action::OpenEditorWorkspace(..)
        | Action::OpenSettings
        | Action::OpenBookmarkEditor
        | Action::OpenHelp
        | Action::OpenTabSetupGuide
        | Action::OpenWindowsSetting => "Open \u{21B5}",
    }
}

fn azure_kind_tag(kind: Kind) -> CandidateTag {
    match kind {
        Kind::PullRequest => tag("PR", PR_TAG_COLORS),
        Kind::WorkItem => tag("Work Item", (rgb(103, 168, 248), DARK_TAG_TEXT)),
        Kind::Pipeline => tag("Pipeline", (rgb(159, 216, 87), DARK_TAG_TEXT)),
        Kind::Project => tag("Project", (rgb(120, 200, 208), DARK_TAG_TEXT)),
    }
}

pub(super) use crate::azure_devops::Kind as AzureIconKind;

pub(super) fn azure_icon_kind(badge: Option<&str>, path: &str) -> Option<AzureIconKind> {
    if badge != Some("AZURE DEVOPS") || !path.starts_with("https://dev.azure.com/") {
        return None;
    }
    if path.contains("/pullrequest/") || path.ends_with("/pullrequestcreate") {
        Some(AzureIconKind::PullRequest)
    } else if path.contains("/_workitems/edit/") || path.contains("/_workitems/create/") {
        Some(AzureIconKind::WorkItem)
    } else if path.contains("/_build") {
        Some(AzureIconKind::Pipeline)
    } else {
        Some(AzureIconKind::Project)
    }
}

fn kind_style(kind: AzureIconKind) -> (COLORREF, &'static str) {
    match kind {
        AzureIconKind::PullRequest => (rgb(191, 90, 242), "⇄"), // 紫
        AzureIconKind::WorkItem => (rgb(0, 120, 212), "◆"),     // 青
        AzureIconKind::Pipeline => (rgb(52, 199, 89), "▶"),     // 緑
        AzureIconKind::Project => (rgb(48, 176, 199), "▦"),     // シアン
    }
}

/// Work Item Type の色と記号。API から取得した色 (`api`) があればそれを使い、
/// 無ければ Azure DevOps 本家の配色に合わせた既定値、それも無ければ
/// Work Item の青にする。記号は API のアイコン ID → Type 名 → 頭文字の順。
pub(super) fn work_item_style(
    work_item_type: &str,
    api: Option<&WorkItemTypeStyle>,
) -> (COLORREF, Cow<'static, str>) {
    let by_name: Option<(COLORREF, &'static str)> =
        match work_item_type.to_ascii_lowercase().as_str() {
            "bug" => Some((rgb(204, 41, 61), "✱")),      // 赤
            "task" => Some((rgb(216, 169, 0), "✓")),     // 黄
            "feature" => Some((rgb(119, 59, 147), "★")), // 紫
            "epic" => Some((rgb(255, 123, 0), "♛")),     // 橙
            _ => None,
        };
    let Some(api) = api else {
        let (color, glyph) = by_name.unwrap_or_else(|| kind_style(AzureIconKind::WorkItem));
        return (color, Cow::Borrowed(glyph));
    };
    let (red, green, blue) = api.color;
    let glyph = api
        .icon
        .as_deref()
        .and_then(icon_glyph)
        .or(by_name.map(|(_, glyph)| glyph))
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(initial(work_item_type)));
    (rgb(red, green, blue), glyph)
}

/// Azure DevOps のアイコン ID に対応する組込みの記号。
fn icon_glyph(icon_id: &str) -> Option<&'static str> {
    Some(match icon_id {
        "icon_insect" => "✱",
        "icon_clipboard" => "✓",
        "icon_trophy" => "★",
        "icon_crown" => "♛",
        "icon_book" => "▤",
        "icon_list" | "icon_gift" => "☰",
        "icon_flame" | "icon_traffic_cone" => "⚠",
        "icon_flag" | "icon_ribbon" => "⚑",
        "icon_test_beaker" | "icon_test_case" | "icon_test_plan" | "icon_test_suite" => "⚗",
        _ => return None,
    })
}

fn initial(work_item_type: &str) -> String {
    work_item_type
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "◆".to_string())
}

fn owned_style((color, glyph): (COLORREF, &'static str)) -> (COLORREF, Cow<'static, str>) {
    (color, Cow::Borrowed(glyph))
}

/// Azure DevOps 候補の行頭アイコン。専用検索ではコマンドや URL からも判定する。
pub(super) fn azure_tile(badge: Option<&str>, entry: &Entry) -> Option<AzureTile> {
    if badge != Some("AZURE DEVOPS") && (badge.is_some() || entry.azure.is_none()) {
        return None;
    }
    let command_kind = match &entry.action {
        Action::ReplaceQuery(query) if entry.path.is_empty() => {
            crate::quick_launch::azure_command(query).map(|(command, _)| match command {
                crate::quick_launch::AzureCommand::PullRequests(_) => AzureIconKind::PullRequest,
                crate::quick_launch::AzureCommand::WorkItems(_) => AzureIconKind::WorkItem,
                crate::quick_launch::AzureCommand::Pipelines(_) => AzureIconKind::Pipeline,
                _ => AzureIconKind::Project,
            })
        }
        Action::AzureLiveWorkItemSearch { .. } => Some(AzureIconKind::WorkItem),
        Action::AzureLivePullRequestSearch { .. } => Some(AzureIconKind::PullRequest),
        Action::AzureLivePipelineSearch { .. } => Some(AzureIconKind::Pipeline),
        _ => None,
    };
    if entry.action == Action::AzureOptimize {
        return Some(AzureTile {
            color: ACCENT,
            glyph: Cow::Borrowed("★"),
            marker: None,
            closed: false,
        });
    }
    let Some(meta) = &entry.azure else {
        let kind = command_kind.or_else(|| azure_icon_kind(badge, &entry.path))?;
        let (color, glyph) = kind_style(kind);
        return Some(AzureTile {
            color,
            glyph: Cow::Borrowed(glyph),
            marker: None,
            closed: false,
        });
    };
    let (color, glyph) = match (meta.kind, meta.work_item_type.as_deref()) {
        (Kind::WorkItem, Some(work_item_type)) => {
            work_item_style(work_item_type, meta.work_item_style.as_ref())
        }
        (Kind::WorkItem, None) => owned_style(kind_style(AzureIconKind::WorkItem)),
        (Kind::PullRequest, _) => owned_style(kind_style(AzureIconKind::PullRequest)),
        (Kind::Pipeline, _) => owned_style(kind_style(AzureIconKind::Pipeline)),
        (Kind::Project, _) => owned_style(kind_style(AzureIconKind::Project)),
    };
    Some(AzureTile {
        color,
        glyph,
        marker: marker_for(meta),
        closed: meta.is_closed(),
    })
}
