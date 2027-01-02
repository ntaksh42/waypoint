use super::super::RowKind;
use super::super::input::{
    first_selectable_row, is_elevatable, last_selectable_row, word_start_before,
};

fn to_utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn deletes_last_word() {
    let text = to_utf16("hello world test");
    let cursor = text.len();
    assert_eq!(
        word_start_before(&text, cursor),
        to_utf16("hello world ").len()
    );
}

#[test]
fn skips_trailing_spaces_before_word() {
    let text = to_utf16("hello world   ");
    let cursor = text.len();
    assert_eq!(word_start_before(&text, cursor), to_utf16("hello ").len());
}

#[test]
fn stops_at_start_of_text() {
    let text = to_utf16("hello");
    let cursor = text.len();
    assert_eq!(word_start_before(&text, cursor), 0);
}

#[test]
fn cursor_in_middle_of_text() {
    let text = to_utf16("foo bar baz");
    let cursor = to_utf16("foo bar ").len();
    assert_eq!(word_start_before(&text, cursor), to_utf16("foo ").len());
}

#[test]
fn cursor_at_zero_is_noop_boundary() {
    let text = to_utf16("hello");
    assert_eq!(word_start_before(&text, 0), 0);
}

#[test]
fn ctrl_backspace_deletes_the_selection_without_touching_the_previous_word() {
    use super::super::input::{delete_word_before_cursor, read_text};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Controls::EM_SETSEL;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, WS_POPUP,
    };
    use windows::core::w;

    let edit = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!("alpha beta gamma"),
            WS_POPUP,
            0,
            0,
            200,
            25,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    unsafe { SendMessageW(edit, EM_SETSEL, Some(WPARAM(6)), Some(LPARAM(10))) };
    delete_word_before_cursor(edit);
    let result = read_text(edit);
    unsafe { DestroyWindow(edit).unwrap() };

    assert_eq!(result, "alpha  gamma");
}

/// End キーは区分見出し行を飛ばして本当の最終項目に着地すること。
/// 見出し行数を差し引かずに `results.len()-1` を直接使うと、見出しの数
/// だけ手前で止まる不具合になる (修正前の実際のバグ)。
#[test]
fn end_key_lands_on_the_last_item_row_skipping_trailing_headers() {
    let rows = [
        RowKind::Header("Folders"),
        RowKind::Item(0),
        RowKind::Item(1),
        RowKind::Header("Apps"),
        RowKind::Item(2),
    ];
    assert_eq!(last_selectable_row(&rows), Some(4));
}

/// Home キーは先頭が見出し行なら次の項目行まで進む
/// (修正前は `select_at(list, 0)` で見出し行自体を選んでしまっていた)。
#[test]
fn home_key_skips_a_leading_header_row() {
    let rows = [
        RowKind::Header("Folders"),
        RowKind::Item(0),
        RowKind::Item(1),
    ];
    assert_eq!(first_selectable_row(&rows), Some(1));
}

#[test]
fn selectable_row_helpers_return_none_for_an_empty_list() {
    assert_eq!(first_selectable_row(&[]), None);
    assert_eq!(last_selectable_row(&[]), None);
}

#[test]
fn keyboard_navigation_skips_search_status_rows() {
    let rows = [RowKind::Message, RowKind::Item(0), RowKind::Message];
    assert_eq!(first_selectable_row(&rows), Some(1));
    assert_eq!(last_selectable_row(&rows), Some(1));
    assert_eq!(
        super::super::input::next_selectable_row(&rows, 0, 1),
        Some(1)
    );
    assert_eq!(super::super::input::next_selectable_row(&rows, 1, 1), None);
    assert_eq!(first_selectable_row(&[RowKind::Message]), None);
}

/// 見出しなしのフラットな一覧では Home/End は単純に先頭・最終行へ着地する。
#[test]
fn home_and_end_on_a_flat_list_without_headers() {
    let rows = [RowKind::Item(0), RowKind::Item(1), RowKind::Item(2)];
    assert_eq!(first_selectable_row(&rows), Some(0));
    assert_eq!(last_selectable_row(&rows), Some(2));
}

/// `Ctrl+Alt+Enter` (FR-9.8.4) が昇格するのはパスを起動する候補だけ。
/// フォルダを含めると Shift/Ctrl の newWindow/reuse 修飾と衝突し、
/// ウィンドウ・URL・内部コマンドは昇格の概念を持たない。
#[test]
fn only_path_launching_candidates_can_be_elevated() {
    use crate::config::OpenMode;
    use crate::quick_launch::Action;

    assert!(is_elevatable(&Action::LaunchApp));
    assert!(is_elevatable(&Action::OpenWithDefaultHandler));

    assert!(!is_elevatable(&Action::OpenFolder(OpenMode::NewWindow)));
    assert!(!is_elevatable(&Action::OpenFolder(OpenMode::Reuse)));
    assert!(!is_elevatable(&Action::FocusWindow(0)));
    assert!(!is_elevatable(&Action::OpenUrl(String::new())));
    assert!(!is_elevatable(&Action::OpenInTerminal));
    assert!(!is_elevatable(&Action::OpenInEditor("code".into())));
    assert!(!is_elevatable(&Action::OpenSettings));
    assert!(!is_elevatable(&Action::OpenBookmarkEditor));
    assert!(!is_elevatable(&Action::OpenWindowsSetting));
    assert!(!is_elevatable(&Action::WebSearch));
}

#[test]
fn pgup_and_pgdn_landing_on_boundary_non_item_rows_return_nearest_item() {
    use super::super::input::next_selectable_row;

    let leading = [
        RowKind::Header("Folders"),
        RowKind::Item(0),
        RowKind::Item(1),
    ];
    assert_eq!(next_selectable_row(&leading, 2, -10), Some(1));
    assert_eq!(next_selectable_row(&leading, 1, -1), None);

    let trailing = [RowKind::Item(0), RowKind::Item(1), RowKind::Message];
    assert_eq!(next_selectable_row(&trailing, 0, 10), Some(1));
    assert_eq!(next_selectable_row(&trailing, 1, 1), None);
}

#[test]
fn word_start_before_clamps_cursor_past_end_of_text() {
    let text = to_utf16("alpha beta");
    assert_eq!(word_start_before(&text, 999), to_utf16("alpha ").len());
}

#[test]
fn reveal_and_elevate_exclude_non_filesystem_and_shell_targets() {
    use super::super::draw_footer::footer_hints;
    use super::super::operations::{
        is_elevatable_entry, is_revealable, is_shell_target, operations,
    };
    use crate::config::OpenMode;
    use crate::quick_launch::{Action, Entry, Operation};

    let make = |path: &str, action: Action| Entry {
        name: "item".into(),
        breadcrumb: String::new(),
        path: path.into(),
        action,
        branch: None,
        azure: None,
    };

    assert!(is_shell_target("shell:Downloads"));
    assert!(is_shell_target("  SHELL:AppsFolder"));
    assert!(!is_shell_target(r"C:\shell\app.exe"));

    let shell_app = make("shell:Downloads", Action::LaunchApp);
    assert!(!is_elevatable_entry(&shell_app));
    assert!(!is_revealable(&shell_app));
    let ops = operations(&shell_app, false);
    assert!(!ops.iter().any(|(op, ..)| *op == Operation::RunElevated));
    assert!(!ops.iter().any(|(op, ..)| *op == Operation::Reveal));
    assert!(!ops.iter().any(|(op, ..)| *op == Operation::AddToFavorites));
    let hints = footer_hints(Some(&shell_app));
    assert!(
        !hints.iter().any(|(_, label)| {
            *label == "As admin" || *label == "Reveal" || *label == "Favorite"
        })
    );
    let shell_item = make("  SHELL:MyComputerFolder", Action::OpenWithDefaultHandler);
    assert!(
        !operations(&shell_item, false)
            .iter()
            .any(|(op, ..)| *op == Operation::AddToFavorites)
    );
    assert!(
        !footer_hints(Some(&shell_item))
            .iter()
            .any(|(_, label)| *label == "Favorite")
    );

    let exe = make(r"C:\Windows\notepad.exe", Action::LaunchApp);
    assert!(is_elevatable_entry(&exe));
    assert!(is_revealable(&exe));

    assert!(is_revealable(&make(
        r"C:\work",
        Action::OpenFolder(OpenMode::Reuse)
    )));
    assert!(!is_revealable(&make(
        "https://example.com",
        Action::OpenUrl("https://example.com".into())
    )));
    assert!(!is_revealable(&make(
        "ms-settings:display",
        Action::OpenWindowsSetting
    )));
    assert!(!is_revealable(&make(
        "vscode-remote://ssh-remote+host/repo",
        Action::OpenEditorWorkspace(
            crate::editor_workspaces::Editor::Code,
            "vscode-remote://ssh-remote+host/repo".into(),
            false,
        ),
    )));
    assert!(!is_revealable(&make("", Action::LaunchApp)));
}
