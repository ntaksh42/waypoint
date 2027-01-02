//! 候補リストの行描画。
//!
//! `draw.rs` が 500 行規約を超えたため分離した。検索窓まわりの描画
//! (`draw.rs`) に対して、こちらは 1 行ぶんの描画と、その行に出す
//! 文字列の組み立てを受け持つ。見出し行とタグの部品は `row_parts.rs`。

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DT_NOPREFIX, DT_WORDBREAK, DeleteObject, DrawTextW, FillRect,
    HFONT, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};

use super::azure_detail::{DOT, azure_detail};
use super::azure_tile::draw_azure_tile;
use super::badge::{azure_tile, entry_tag};
use super::draw::{draw_text, draw_text_path, measured_width};
use super::draw_icons::{
    FaviconFallback, draw_command_icon, draw_favicon_icon, draw_path_icon, draw_window_icon,
    draw_windows_setting_icon,
};
use super::layout::scale;
use super::row_parts::{TagStyle, draw_section_header, draw_tag_right_aligned};
use super::{
    ACCENT, BACKGROUND, BRANCH_BORDER, BRANCH_TEXT, SELECTED_BG, SELECTED_HIGHLIGHT,
    SELECTED_TAG_BORDER, SELECTED_TEXT_MUTED, SELECTED_TEXT_SECONDARY, STATE, TAG_RIGHT, TEXT_LEFT,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::quick_launch::{Action, Entry};

/// 1 行の描画に使うフォント一式。STATE の借用を描画前に解くため値で持ち出す。
#[derive(Clone, Copy)]
struct RowFonts {
    name: Option<HFONT>,
    detail: Option<HFONT>,
    highlight: Option<HFONT>,
    tag: Option<HFONT>,
    header: Option<HFONT>,
}

/// `rows[header_row]` の見出しに続く項目行の数 (次の見出しまで)。
pub(super) fn section_count(rows: &[super::RowKind], header_row: usize) -> usize {
    rows.iter()
        .skip(header_row + 1)
        .take_while(|row| matches!(row, super::RowKind::Item(_)))
        .count()
}

pub(super) unsafe fn draw_list_item(draw: &DRAWITEMSTRUCT) {
    if draw.itemID == u32::MAX {
        return;
    }
    let Some((row, entry, empty_message, fonts, dpi, badge, highlight_term, count)) =
        STATE.with(|state| {
            let state = state.borrow();
            let row = state.rows.get(draw.itemID as usize).copied()?;
            let entry = match row {
                super::RowKind::Item(index) => Some(state.results.get(index)?.clone()),
                super::RowKind::Header(_) | super::RowKind::Message => None,
            };
            let count = match row {
                super::RowKind::Header(_) => section_count(&state.rows, draw.itemID as usize),
                _ => 0,
            };
            Some((
                row,
                entry,
                state.empty_message.clone(),
                RowFonts {
                    name: state.name_font,
                    detail: state.detail_font,
                    highlight: state.highlight_font,
                    tag: state.tag_font,
                    header: state.header_font,
                },
                state.dpi,
                state.badge,
                state.highlight_term.clone(),
                count,
            ))
        })
    else {
        return;
    };

    unsafe {
        let selected = draw.itemState.0 & ODS_SELECTED.0 != 0;
        let background = CreateSolidBrush(BACKGROUND);
        FillRect(draw.hDC, &draw.rcItem, background);
        let _ = DeleteObject(background.into());

        if let super::RowKind::Header(label) = row {
            draw_section_header(
                draw.hDC,
                label,
                count,
                draw.rcItem,
                dpi,
                fonts.header,
                fonts.tag,
            );
            return;
        }

        let Some(entry) = entry else {
            if let (Some(message), Some(font)) = (empty_message, fonts.detail) {
                let old = SelectObject(draw.hDC, font.into());
                SetBkMode(draw.hDC, TRANSPARENT);
                SetTextColor(draw.hDC, TEXT_SECONDARY);
                let mut rect = draw.rcItem;
                rect.left += scale(16, dpi);
                if badge == Some("AZURE DEVOPS") {
                    rect.right -= scale(16, dpi);
                    rect.top += scale(4, dpi);
                    let mut text: Vec<u16> = message.encode_utf16().collect();
                    DrawTextW(draw.hDC, &mut text, &mut rect, DT_WORDBREAK | DT_NOPREFIX);
                } else {
                    draw_text(draw.hDC, &message, &mut rect);
                }
                SelectObject(draw.hDC, old);
            }
            return;
        };

        // 選択行は行全体を青で塗る。旧描画 (暗い灰色 + 枠線 + 左端のバー) は
        // 地との差が小さく、キーボードで移動したときに選択位置を見失いやすかった。
        // 非選択行の区切り線も、見出しと紛れて雑然とするため引かない。
        if selected {
            let card = RECT {
                left: draw.rcItem.left,
                top: draw.rcItem.top + scale(1, dpi),
                right: draw.rcItem.right,
                bottom: draw.rcItem.bottom - scale(1, dpi),
            };
            let card_brush = CreateSolidBrush(SELECTED_BG);
            let card_pen = CreatePen(PS_SOLID, 1, SELECTED_BG);
            let old_brush = SelectObject(draw.hDC, card_brush.into());
            let old_pen = SelectObject(draw.hDC, card_pen.into());
            let radius = scale(12, dpi);
            let _ = RoundRect(
                draw.hDC,
                card.left,
                card.top,
                card.right,
                card.bottom,
                radius,
                radius,
            );
            SelectObject(draw.hDC, old_brush);
            SelectObject(draw.hDC, old_pen);
            let _ = DeleteObject(card_brush.into());
            let _ = DeleteObject(card_pen.into());
        }

        draw_entry_icon(draw, &entry, badge, selected, dpi, fonts.name);
        let text_left = draw.rcItem.left + scale(TEXT_LEFT, dpi);
        let text_right =
            draw_trailing_tags(draw, &entry, badge, selected, dpi, fonts.tag).max(text_left);

        SetBkMode(draw.hDC, TRANSPARENT);

        if let Some(font) = fonts.name {
            let old = SelectObject(draw.hDC, font.into());
            let mut rect = RECT {
                left: text_left,
                top: draw.rcItem.top + scale(3, dpi),
                right: text_right,
                bottom: draw.rcItem.top + scale(22, dpi),
            };
            let ranges = crate::quick_launch::highlight_ranges(&entry.name, &highlight_term);
            let highlight_color = if selected { SELECTED_HIGHLIGHT } else { ACCENT };
            // 完了済みの Azure DevOps 候補 (Completed PR 等) は名前も沈めて、
            // 日常的に開く未完了の候補と見分けやすくする。選択行は読めることを優先する。
            let closed = entry.azure.as_ref().is_some_and(|meta| meta.is_closed());
            let name_color = if closed && !selected {
                TEXT_SECONDARY
            } else {
                TEXT_PRIMARY
            };
            super::highlight::draw_text_highlighted(
                draw.hDC,
                &entry.name,
                &ranges,
                &mut rect,
                name_color,
                highlight_color,
                fonts.highlight,
            );
            SelectObject(draw.hDC, old);
        }

        if let Some(font) = fonts.detail {
            let old = SelectObject(draw.hDC, font.into());
            let mut rect = RECT {
                left: text_left,
                top: draw.rcItem.top + scale(21, dpi),
                right: text_right,
                bottom: draw.rcItem.top + scale(37, dpi),
            };
            // breadcrumb を主、path を一段暗い色の補足として続ける。
            // 長いパスは中央を省略し、末尾のフォルダ名・ファイル名を残す。
            let (primary_color, secondary_color) = if selected {
                (SELECTED_TEXT_SECONDARY, SELECTED_TEXT_MUTED)
            } else {
                (TEXT_SECONDARY, TEXT_MUTED)
            };
            if let Some(detail) = azure_detail(&entry) {
                // どのプロジェクト / リポジトリの項目かを先頭に色を変えて出す。
                SetTextColor(draw.hDC, if selected { SELECTED_HIGHLIGHT } else { ACCENT });
                let location_width = measured_width(draw.hDC, &detail.location, &rect);
                draw_text(draw.hDC, &detail.location, &mut rect);
                if !detail.rest.is_empty() {
                    let mut rest_rect = rect;
                    rest_rect.left = (rect.left + location_width).min(rect.right);
                    if rest_rect.left < rest_rect.right {
                        SetTextColor(draw.hDC, primary_color);
                        draw_text(draw.hDC, &format!("{DOT}{}", detail.rest), &mut rest_rect);
                    }
                }
                SelectObject(draw.hDC, old);
                return;
            }
            SetTextColor(draw.hDC, primary_color);
            let primary = detail_primary(&entry);
            let primary_width = measured_width(draw.hDC, &primary, &rect);
            if detail_primary_is_path(&entry) {
                draw_text_path(draw.hDC, &primary, &mut rect);
            } else {
                draw_text(draw.hDC, &primary, &mut rect);
            }
            if let Some(path) = detail_secondary(&entry) {
                let mut secondary_rect = rect;
                secondary_rect.left = (rect.left + primary_width).min(rect.right);
                if secondary_rect.left < secondary_rect.right {
                    SetTextColor(draw.hDC, secondary_color);
                    draw_text_path(draw.hDC, &path, &mut secondary_rect);
                }
            }
            SelectObject(draw.hDC, old);
        }
    }
}

/// 行頭のアイコンを描く。
unsafe fn draw_entry_icon(
    draw: &DRAWITEMSTRUCT,
    entry: &Entry,
    badge: Option<&str>,
    selected: bool,
    dpi: u32,
    name_font: Option<HFONT>,
) {
    unsafe {
        if let Some(tile) = azure_tile(badge, entry) {
            let row_bg = if selected { SELECTED_BG } else { BACKGROUND };
            draw_azure_tile(draw.hDC, &tile, draw.rcItem, dpi, name_font, row_bg);
            return;
        }
        match entry.action {
            Action::OpenFolder(_)
            | Action::OpenWithDefaultHandler
            | Action::LaunchApp
            | Action::OpenInTerminal
            | Action::OpenInEditor(_)
            | Action::OpenEditorWorkspace(..)
            | Action::OpenClaudeCode(_)
            | Action::OpenCodex
            | Action::ResumeAgentSession(..) => {
                draw_path_icon(draw.hDC, &entry.path, draw.rcItem, dpi)
            }
            // `cc ` のフォルダ候補 (`claude_code_folder_entries`) は検索欄を
            // 補完する `ReplaceQuery` だが、実体はフォルダなので他の
            // フォルダ候補と同じアイコンにする。`az` のサブコマンド補完など
            // path を持たない `ReplaceQuery` は下のコマンドアイコンへ回す。
            Action::ReplaceQuery(_) if !entry.path.is_empty() => {
                draw_path_icon(draw.hDC, &entry.path, draw.rcItem, dpi)
            }
            // `k ` は実行ファイルのアイコン。パスが取れないプロセス (保護プロセス等) は
            // 下のコマンドアイコンへ回す
            Action::KillProcess(_) if !entry.path.is_empty() => {
                draw_path_icon(draw.hDC, &entry.path, draw.rcItem, dpi)
            }
            Action::FocusWindow(hwnd) => {
                draw_window_icon(draw.hDC, HWND(hwnd as *mut _), draw.rcItem, dpi)
            }
            Action::FocusAliasedWindow(instance) => {
                draw_window_icon(draw.hDC, HWND(instance.hwnd as *mut _), draw.rcItem, dpi)
            }
            Action::OpenUrl(_) => draw_favicon_icon(
                draw.hDC,
                &entry.path,
                draw.rcItem,
                dpi,
                FaviconFallback::Bookmark,
            ),
            Action::FocusBrowserTab(_) => draw_favicon_icon(
                draw.hDC,
                &entry.path,
                draw.rcItem,
                dpi,
                FaviconFallback::Tab,
            ),
            Action::WebSearch => draw_favicon_icon(
                draw.hDC,
                &entry.path,
                draw.rcItem,
                dpi,
                FaviconFallback::Web,
            ),
            Action::OpenWindowsSetting => draw_windows_setting_icon(
                draw.hDC,
                draw.rcItem,
                dpi,
                &entry.path,
                selected,
                name_font,
            ),
            Action::ReplaceQuery(_)
            | Action::AzureLiveWorkItemSearch { .. }
            | Action::AzureLivePullRequestSearch { .. }
            | Action::AzureLivePipelineSearch { .. }
            | Action::AzureOptimize
            | Action::OpenSettings
            | Action::OpenBookmarkEditor
            | Action::OpenHelp
            | Action::OpenTabSetupGuide
            | Action::CopyResult
            | Action::MenuOperation(_)
            | Action::KillProcess(_) => draw_command_icon(draw.hDC, draw.rcItem, dpi, name_font),
        }
    }
}

const MAX_BRANCH_TAG_WIDTH: i32 = 180;
const MIN_NAME_WIDTH: i32 = 160;
const MIN_BRANCH_TAG_WIDTH: i32 = 24;

/// ブランチタグの最大幅。候補名・アイコンの領域を確保しつつ上限で抑える (#313)。
pub(super) fn max_branch_tag_width(row_left: i32, tag_right: i32, dpi: u32) -> i32 {
    let available = tag_right
        - (row_left + scale(TEXT_LEFT, dpi) + scale(MIN_NAME_WIDTH, dpi) + scale(12, dpi));
    let capped = available.min(scale(MAX_BRANCH_TAG_WIDTH, dpi));
    if capped < scale(MIN_BRANCH_TAG_WIDTH, dpi) {
        0
    } else {
        capped
    }
}

/// 行の右端に、種別タグと Git ブランチを
/// 右から順に描き、名前・詳細テキストが使える右端の x 座標を返す。
/// ブランチは旧描画では名前の後ろに `[main]` と連結していたが、
/// 長い名前だと省略記号で消えるため独立したタグにした。
unsafe fn draw_trailing_tags(
    draw: &DRAWITEMSTRUCT,
    entry: &Entry,
    badge: Option<&str>,
    selected: bool,
    dpi: u32,
    font: Option<HFONT>,
) -> i32 {
    let text_right = draw.rcItem.right - scale(TAG_RIGHT, dpi);
    let Some(font) = font else {
        return text_right;
    };
    let row_bg = if selected { SELECTED_BG } else { BACKGROUND };
    unsafe {
        let (label, style) = entry_tag(entry, badge);
        let mut left =
            draw_tag_right_aligned(draw.hDC, label, text_right, draw.rcItem, dpi, font, style);
        if let Some(branch) = entry.branch.as_deref() {
            let style = if selected {
                TagStyle {
                    fill: row_bg,
                    border: SELECTED_TAG_BORDER,
                    text: SELECTED_TEXT_SECONDARY,
                }
            } else {
                TagStyle {
                    fill: row_bg,
                    border: BRANCH_BORDER,
                    text: BRANCH_TEXT,
                }
            };
            let right = left - scale(8, dpi);
            let max_width = max_branch_tag_width(draw.rcItem.left, right, dpi);
            if max_width > 0 {
                left = super::row_parts::draw_tag_right_aligned_capped(
                    draw.hDC,
                    branch,
                    right,
                    max_width,
                    draw.rcItem,
                    dpi,
                    font,
                    style,
                );
            }
        }
        (left - scale(12, dpi)).max(draw.rcItem.left + scale(TEXT_LEFT, dpi))
    }
}

/// 開いているウィンドウの breadcrumb の接頭辞 (`index.rs`)。区分見出し・種別
/// タグと重複するので、詳細行ではプロセス名だけを出す (検索対象としては残す)。
const OPEN_WINDOWS_PREFIX: &str = "Open Windows — ";

/// breadcrumb がパスの先頭部分そのもの (`E:\` と `E:\waypoint` 等) か。
/// そのまま 2 つ並べると同じ情報が 2 度出るだけなので、パスに一本化する。
fn breadcrumb_is_path_prefix(entry: &Entry) -> bool {
    let crumb = &entry.breadcrumb;
    !crumb.is_empty()
        && entry.path.len() >= crumb.len()
        && entry.path.is_char_boundary(crumb.len())
        && entry.path[..crumb.len()].eq_ignore_ascii_case(crumb)
}

/// 詳細行の主表示がパス (中央省略で描く対象) か。
pub(super) fn detail_primary_is_path(entry: &Entry) -> bool {
    entry.breadcrumb.is_empty() || breadcrumb_is_path_prefix(entry)
}

/// スタートメニューの `Programs` フォルダ。アプリ候補のパスは全件これで
/// 始まり、詳細行の幅を食うだけで識別に役立たないので表示上は短縮する。
const START_MENU_PROGRAMS: &str = r"\Microsoft\Windows\Start Menu\Programs\";

/// 詳細行に出すパス。スタートメニュー配下は `Start Menu\…` に縮める
/// (Enter・コピーで使う実パスは変えない)。
pub(super) fn display_path(path: &str) -> String {
    match path.find(START_MENU_PROGRAMS) {
        Some(at) => format!(r"Start Menu\{}", &path[at + START_MENU_PROGRAMS.len()..]),
        None => path.to_string(),
    }
}

pub(super) fn detail_primary(entry: &Entry) -> String {
    if detail_primary_is_path(entry) {
        display_path(&entry.path)
    } else if let Some(process) = entry.breadcrumb.strip_prefix(OPEN_WINDOWS_PREFIX) {
        process.to_string()
    } else if let Some(detail) = azure_detail(entry) {
        detail.joined()
    } else {
        entry.breadcrumb.clone()
    }
}

/// breadcrumb の右側に淡色で続けるパス (中黒で区切る)。breadcrumb が無い、または
/// パスと同じ内容を primary で既に出している場合は None。
/// Azure DevOps 項目は breadcrumb 自体に作成者などの有益情報を持つため、
/// 冗長でしかない URL は表示しない。
pub(super) fn detail_secondary(entry: &Entry) -> Option<String> {
    (!detail_primary_is_path(entry)
        && !entry.path.is_empty()
        && !entry.breadcrumb.starts_with("Azure DevOps —"))
    .then(|| format!("  \u{00B7}  {}", display_path(&entry.path)))
}

/// リストボックスへ渡すプレーンラベル用の補足テキスト。
/// 実描画は `draw_list_item` (オーナードロー) が行うため、ここは
/// アクセシビリティ・内部データとしての文字列表現に過ぎない。
pub(super) fn entry_context(entry: &Entry) -> String {
    match detail_secondary(entry) {
        Some(secondary) => format!("{}{}", detail_primary(entry), secondary),
        None => detail_primary(entry),
    }
}
