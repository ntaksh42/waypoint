use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SetWindowTextW};
use windows::core::HSTRING;

use super::super::{STATE, action_menu, alias_edit, ensure_window, input};
use crate::config::OpenMode;
use crate::quick_launch::{Action, Entry, Operation};

fn names() -> Vec<String> {
    STATE.with(|state| {
        state
            .borrow()
            .results
            .iter()
            .map(|entry| entry.name.clone())
            .collect()
    })
}

fn type_query(text: &str) {
    let edit = STATE.with(|state| state.borrow().edit).unwrap();
    unsafe { SetWindowTextW(edit, &HSTRING::from(text)).unwrap() };
}

#[test]
fn calculation_prefix_list_action_menu_and_alias_list_work_in_the_window() {
    let owner = unsafe {
        windows::Win32::UI::WindowsAndMessaging::CreateWindowExW(
            Default::default(),
            windows::core::w!("STATIC"),
            windows::core::w!("owner"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    ensure_window(owner).unwrap();

    // 計算結果は 1 行目 (FR-9.32)。打ち足しても作り直される
    type_query("1+2");
    assert_eq!(names().first().map(String::as_str), Some("3"));
    type_query("1+20");
    assert_eq!(names().first().map(String::as_str), Some("21"));

    // `?` はプレフィックスの一覧で、`??` はその一覧を引き継がない (FR-9.31)
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.index.prefix_list = crate::quick_launch::prefix_list_entries(&Default::default());
    });
    type_query("?");
    assert!(names().iter().any(|name| name.starts_with("k  ")));
    type_query("??");
    assert!(!names().iter().any(|name| name.starts_with("k  ")));

    // `al ` の行から F2 を押しても、別名の対象は表示用に足した文字列を含まない
    let folder = Entry {
        name: "waypoint".into(),
        breadcrumb: "Dev".into(),
        path: r"E:\waypoint".into(),
        action: Action::OpenFolder(OpenMode::Reuse),
        branch: None,
        azure: None,
    };
    STATE.with(|state| {
        state
            .borrow_mut()
            .index
            .aliases
            .set(&folder, vec!["wp".into()]);
    });
    type_query("al ");
    assert_eq!(names(), ["waypoint"]);

    // 操作一覧は開く前の一覧へ戻る (FR-9.33)
    let before = STATE.with(|state| state.borrow().results.clone());
    action_menu::begin();
    assert!(action_menu::is_active());
    assert!(names().contains(&"Open in PowerShell".to_string()));
    type_query("copy");
    assert_eq!(names(), ["Copy path"]);
    assert_eq!(
        input::selected_entry().map(|entry| entry.action),
        Some(Action::MenuOperation(Operation::CopyPath))
    );
    assert!(action_menu::close().is_some());
    assert!(!action_menu::is_active());
    assert_eq!(STATE.with(|state| state.borrow().results.clone()), before);
    let edit = STATE.with(|state| state.borrow().edit).unwrap();
    assert_eq!(input::read_text(edit), "al ");

    alias_edit::begin();
    assert_eq!(names(), ["waypoint"]);
    assert_eq!(
        STATE.with(|state| state.borrow().results[0].breadcrumb.clone()),
        "Dev"
    );
    alias_edit::cancel();

    // 一覧から開き方を差し替えて実行すると、その action が常駐部へ渡る
    action_menu::begin();
    type_query("new window");
    action_menu::run();
    let pending = STATE.with(|state| state.borrow_mut().pending.take());
    assert_eq!(
        pending.map(|entry| entry.action),
        Some(Action::OpenFolder(OpenMode::NewWindow))
    );

    let window = STATE.with(|state| state.borrow().window).unwrap();
    unsafe {
        DestroyWindow(window).unwrap();
        DestroyWindow(owner).unwrap();
    }
}
