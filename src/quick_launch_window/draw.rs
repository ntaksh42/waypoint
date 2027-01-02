//! 検索窓・候補リストの描画本体。

use super::badge::{badge_color, shows_live_search_hint};
use super::draw_icons::backdrop_tint;
use super::layout::{scale, weekday_label};
use super::{
    ACCENT, BADGE_WIDTH, EDIT_HEIGHT, PADDING, SEARCH_ICON, STATE, SURFACE_BORDER, SURFACE_HOVER,
    TEXT_MUTED,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BS_SOLID, BeginPaint, CreatePen, CreateSolidBrush, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS,
    DT_NOPREFIX, DT_PATH_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, Ellipse,
    EndPaint, ExtCreatePen, FillRect, GetStockObject, HDC, HFONT, LOGBRUSH, LineTo, MoveToEx,
    NULL_BRUSH, PAINTSTRUCT, PS_ENDCAP_ROUND, PS_GEOMETRIC, PS_SOLID, RoundRect, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};

pub(super) fn paint_window(window: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let hdc = BeginPaint(window, &mut paint);
        let mut client = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client);
        // LB_GETCURSEL は SendMessageW。STATE の借用より先に読む
        let selected_row = super::input::current_selection(STATE.with(|state| state.borrow().list));
        let (
            hints,
            position,
            dpi,
            background,
            surface,
            badge,
            detail_font,
            everything_flags,
            everything_active,
            live_hint,
            tag_font,
        ) = STATE.with(|state| {
            let state = state.borrow();
            let badge = if state.copy_feedback {
                Some("COPIED")
            } else {
                state.badge
            };
            let entry = selected_row.and_then(|row| super::input::entry_at_row(&state, row));
            // 見出し行を除いた項目行だけの行番号。位置表示 ("3 / 24") の
            // 分母と、選択行が項目の何番目かを数えるのに使う
            let item_rows: Vec<usize> = state
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| matches!(row, super::RowKind::Item(_)))
                .map(|(index, _)| index)
                .collect();
            let rank = selected_row.and_then(|row| item_rows.iter().position(|&i| i == row));
            (
                if state.action_menu.is_some() {
                    super::draw_footer::action_menu_hints()
                } else if state.alias_edit.is_some() {
                    super::draw_footer::alias_edit_hints()
                } else {
                    super::draw_footer::footer_hints(entry.as_ref())
                },
                super::draw_footer::footer_position(rank, item_rows.len()),
                state.dpi,
                state.background_brush,
                state.surface_brush,
                badge,
                state.detail_font,
                state.everything_flags,
                state.everything_active,
                state.live_search_hint,
                state.tag_font,
            )
        });
        if let Some(background) = background {
            FillRect(hdc, &client, background);
        }
        if let Some(surface) = surface {
            let padding = scale(PADDING, dpi);
            let edit_height = scale(EDIT_HEIGHT, dpi);
            let search = RECT {
                left: padding,
                top: padding,
                right: client.right - padding,
                bottom: padding + edit_height,
            };
            // 枠線を塗りつぶしと同じ SURFACE にすると検索窓の輪郭が消えて
            // 背景と一体化して見えるため、地よりはっきり明るい色で縁取る。
            let surface_pen = CreatePen(PS_SOLID, 1, SURFACE_BORDER);
            let old_pen = SelectObject(hdc, surface_pen.into());
            let old_brush = SelectObject(hdc, surface.into());
            let radius = scale(16, dpi);
            let _ = RoundRect(
                hdc,
                search.left,
                search.top,
                search.right,
                search.bottom,
                radius,
                radius,
            );
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(surface_pen.into());
            draw_search_icon(hdc, search, dpi);

            if let Some(badge) = badge {
                draw_badge(hdc, badge, search, dpi, detail_font, live_hint);
                if everything_active {
                    draw_everything_flag_badges(hdc, everything_flags, search, dpi, detail_font);
                }
            } else {
                draw_clock(hdc, search, dpi, detail_font);
            }
        }
        super::draw_footer::draw_footer(hdc, client, dpi, tag_font, &hints, position.as_deref());
        let _ = EndPaint(window, &paint);
    }
}

/// 検索窓の左端に虫眼鏡を描く。入力欄はこの幅だけ右へずらしてある
/// (`SEARCH_ICON_WIDTH`、dispatch.rs の WM_SIZE)。
unsafe fn draw_search_icon(hdc: HDC, search: RECT, dpi: u32) {
    let radius = scale(7, dpi);
    let center_x = search.left + scale(16, dpi);
    let center_y = (search.top + search.bottom) / 2 - scale(2, dpi);
    let diagonal = scale(5, dpi);
    let end = diagonal + scale(5, dpi);
    let stroke = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: SEARCH_ICON,
        lbHatch: 0,
    };
    unsafe {
        let pen = ExtCreatePen(
            PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_SOLID,
            scale(2, dpi) as u32,
            &stroke,
            None,
        );
        let old_pen = SelectObject(hdc, pen.into());
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = Ellipse(
            hdc,
            center_x - radius,
            center_y - radius,
            center_x + radius,
            center_y + radius,
        );
        let _ = MoveToEx(hdc, center_x + diagonal, center_y + diagonal, None);
        let _ = LineTo(hdc, center_x + end, center_y + end);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        let _ = DeleteObject(pen.into());
    }
}

/// 検索窓の右端に、アクティブなプレフィックスモードの名前を丸バッジで描く。
pub(super) unsafe fn draw_badge(
    hdc: HDC,
    badge: &str,
    search: RECT,
    dpi: u32,
    detail_font: Option<HFONT>,
    // 現在の入力で `Ctrl+Enter` の Live 検索が実際に成立するか。
    // `az project` / `az optimize` は検索対象を持たず Live にならないので、
    // バッジも通常表示に戻す (表示と挙動の食い違いを残さない)
    live_hint: bool,
) {
    unsafe {
        let color = badge_color(badge);
        let height = scale(20, dpi);
        let width = scale(BADGE_WIDTH, dpi) - scale(16, dpi);
        let rect = RECT {
            left: search.right - scale(10, dpi) - width,
            top: search.top + (search.bottom - search.top - height) / 2,
            right: search.right - scale(10, dpi),
            bottom: search.top + (search.bottom - search.top - height) / 2 + height,
        };
        // バッジ地はカードと同じ低彩度トーンにし、縁取りだけモード色を残す。
        // 塗りつぶし全体を原色にすると検索窓から浮いて見えるため
        // (計画: 検索窓・バッジ周りの調整)。
        let brush = CreateSolidBrush(backdrop_tint(color));
        let radius = height / 2;
        let old_brush = SelectObject(hdc, brush.into());
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius,
            radius,
        );
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());

        if let Some(font) = detail_font {
            let old_font = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, color);
            let mut text_rect = rect;
            let label = if live_hint && shows_live_search_hint(Some(badge)) {
                "Ctrl+Enter  Live"
            } else {
                badge
            };
            draw_text_centered(hdc, label, &mut text_rect);
            SelectObject(hdc, old_font);
        }
    }
}

/// バッジ非表示中の検索窓の右端に、日付・曜日・現在時刻を淡色で描く。
pub(super) unsafe fn draw_clock(hdc: HDC, search: RECT, dpi: u32, detail_font: Option<HFONT>) {
    let time = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let text = format!(
        "{}/{} {} {:02}:{:02}",
        time.wMonth,
        time.wDay,
        weekday_label(time.wDayOfWeek),
        time.wHour,
        time.wMinute
    );
    unsafe {
        let Some(font) = detail_font else { return };
        let width = scale(BADGE_WIDTH, dpi) - scale(16, dpi);
        let mut rect = RECT {
            left: search.right - scale(10, dpi) - width,
            top: search.top,
            right: search.right - scale(10, dpi),
            bottom: search.bottom,
        };
        let old_font = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, TEXT_MUTED);
        draw_text_centered(hdc, &text, &mut rect);
        SelectObject(hdc, old_font);
    }
}

fn everything_flag_labels(flags: u32) -> Vec<&'static str> {
    [
        (crate::everything::MATCH_CASE, "Cc"),
        (crate::everything::MATCH_WHOLE_WORD, "W"),
        (crate::everything::REGEX, ".*"),
    ]
    .into_iter()
    .filter(|(flag, _)| flags & flag != 0)
    .map(|(_, label)| label)
    .collect()
}

fn everything_flag_pill_width(label: &str, dpi: u32) -> i32 {
    scale(10, dpi) * 2 + scale(8, dpi) * label.chars().count() as i32
}

/// アクティブな Everything フラグピルが占める幅 (隙間込み)。
/// `WM_SIZE` で入力欄の右端から差し引き、文字との重なりを防ぐ (#253)。
pub(super) fn everything_flags_reserved_width(flags: u32, active: bool, dpi: u32) -> i32 {
    if !active {
        return 0;
    }
    let gap = scale(6, dpi);
    everything_flag_labels(flags)
        .into_iter()
        .map(|label| everything_flag_pill_width(label, dpi) + gap)
        .sum()
}

/// `f ` モードでアクティブな Everything 検索フラグを、モードバッジの
/// 左側へ小さいピルとして並べて描く (Alt+C/W/R でトグルした状態の可視化)。
pub(super) unsafe fn draw_everything_flag_badges(
    hdc: HDC,
    flags: u32,
    search: RECT,
    dpi: u32,
    detail_font: Option<HFONT>,
) {
    let active = everything_flag_labels(flags);
    if active.is_empty() {
        return;
    }

    unsafe {
        let height = scale(20, dpi);
        let gap = scale(6, dpi);
        let badge_left_edge =
            search.right - scale(10, dpi) - (scale(BADGE_WIDTH, dpi) - scale(16, dpi));
        let mut right = badge_left_edge - gap;
        for label in active {
            let width = everything_flag_pill_width(label, dpi);
            let rect = RECT {
                left: right - width,
                top: search.top + (search.bottom - search.top - height) / 2,
                right,
                bottom: search.top + (search.bottom - search.top - height) / 2 + height,
            };
            let brush = CreateSolidBrush(SURFACE_HOVER);
            let pen = CreatePen(PS_SOLID, 1, ACCENT);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, pen.into());
            let radius = height / 2;
            let _ = RoundRect(
                hdc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                radius,
                radius,
            );
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(pen.into());

            if let Some(font) = detail_font {
                let old_font = SelectObject(hdc, font.into());
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, ACCENT);
                let mut text_rect = rect;
                draw_text_centered(hdc, label, &mut text_rect);
                SelectObject(hdc, old_font);
            }

            right = rect.left - gap;
        }
    }
}

/// `text` を `bounds` の幅制約 (`DT_END_ELLIPSIS` 込み) で描いたときの実幅を測る。
/// 実際には描画しない (`DT_CALCRECT`)。詳細行で breadcrumb (primary) の直後に
/// path (secondary) を続けて描く開始 x 座標を決めるために使う。
pub(super) unsafe fn measured_width(hdc: HDC, text: &str, bounds: &RECT) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut calc_rect = *bounds;
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            &mut calc_rect,
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX | DT_CALCRECT,
        );
    }
    calc_rect.right - calc_rect.left
}

pub(super) unsafe fn draw_text(hdc: HDC, text: &str, rect: &mut RECT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            rect,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}

/// パスを含むテキストを描く。バックスラッシュを含む (ファイルシステムのパス)
/// なら中央を省略して末尾のフォルダ名・ファイル名を残し、それ以外 (URL 等) は
/// 通常どおり末尾を省略する。`DT_PATH_ELLIPSIS` はバックスラッシュを区切りと
/// みなすため、URL に使うと先頭側が消えて何のページか分からなくなる。
pub(super) unsafe fn draw_text_path(hdc: HDC, text: &str, rect: &mut RECT) {
    let ellipsis = if text.contains('\\') {
        DT_PATH_ELLIPSIS
    } else {
        DT_END_ELLIPSIS
    };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            rect,
            DT_SINGLELINE | DT_VCENTER | ellipsis | DT_NOPREFIX,
        );
    }
}

/// バッジの文字を水平・垂直とも中央揃えで描く。
pub(super) unsafe fn draw_text_centered(hdc: HDC, text: &str, rect: &mut RECT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            rect,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
        );
    }
}

/// 幅制限付きタグの文字を中央揃え + 末尾省略で描く (#313)。
pub(super) unsafe fn draw_text_centered_ellipsis(hdc: HDC, text: &str, rect: &mut RECT) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            rect,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}
