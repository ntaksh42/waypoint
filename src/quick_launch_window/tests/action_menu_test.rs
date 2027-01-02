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

fn make_launcher() -> windows::Win32::Foundation::HWND {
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
    owner
}

fn destroy_launcher(owner: windows::Win32::Foundation::HWND) {
    let window = STATE.with(|state| state.borrow().window).unwrap();
    unsafe {
        DestroyWindow(window).unwrap();
        DestroyWindow(owner).unwrap();
    }
}

#[test]
fn typing_more_of_a_bookmark_url_keeps_the_result_with_path_search_off() {
    let owner = make_launcher();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.index.search_paths = false;
        state.index.bookmarks = vec![Entry {
            name: "Guide".into(),
            breadcrumb: String::new(),
            path: "https://example.test/yellow".into(),
            action: Action::OpenUrl("https://example.test/yellow".into()),
            branch: None,
            azure: None,
        }];
    });
    type_query("b yell");
    let first = names();
    type_query("b yellow");
    let second = names();
    destroy_launcher(owner);
    assert_eq!(first, ["Guide"]);
    assert_eq!(second, ["Guide"]);
}

#[test]
fn results_with_equal_scores_stay_in_index_order_when_typing() {
    let owner = make_launcher();
    STATE.with(|state| {
        state.borrow_mut().index.entries = ["zzqv", "qxqv"]
            .into_iter()
            .map(|name| Entry {
                name: name.into(),
                breadcrumb: String::new(),
                path: String::new(),
                action: Action::OpenFolder(OpenMode::Reuse),
                branch: None,
                azure: None,
            })
            .collect();
    });
    type_query("q");
    let starting = names();
    type_query("qv");
    let refined = names();
    type_query("");
    type_query("qv");
    let direct = names();
    destroy_launcher(owner);
    assert_eq!(starting, ["qxqv", "zzqv"]);
    assert_eq!(direct, ["zzqv", "qxqv"]);
    assert_eq!(refined, direct);
}

#[test]
fn windows_settings_search_keeps_its_dedicated_search_keys() {
    let owner = make_launcher();
    STATE.with(|state| state.borrow_mut().index.windows_settings = true);
    type_query("ws");
    type_query("ws ");
    let listed = names();
    type_query("ws 環境");
    type_query("ws 環境変数");
    let filtered = names();
    destroy_launcher(owner);
    assert!(listed.iter().any(|name| name == "Display"));
    assert_eq!(
        filtered.first().map(String::as_str),
        Some("Environment Variables")
    );
}

#[test]
fn closing_the_action_menu_preserves_live_azure_results_through_background_refreshes() {
    use super::super::azure_live::{LiveSearchKind, apply_live_results};
    use super::super::list::populate_list;

    let owner = make_launcher();
    type_query("az wit report");
    let entry = Entry {
        name: "Live report".into(),
        breadcrumb: String::new(),
        path: "https://example.com/report".into(),
        action: Action::OpenUrl("https://example.com/report".into()),
        branch: None,
        azure: None,
    };
    let (list, labels, rows) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let (labels, rows, _) = apply_live_results(
            &mut state,
            LiveSearchKind::WorkItems,
            vec![entry.clone()],
            None,
        );
        (state.list.unwrap(), labels, rows)
    });
    populate_list(list, &labels, &rows);
    action_menu::begin();
    let opened = action_menu::is_active();
    let restored = action_menu::close();
    super::super::configure_dynamic(&Default::default(), &Default::default());
    let after_refresh = input::selected_entry();
    destroy_launcher(owner);

    assert!(opened);
    assert_eq!(restored.as_ref(), Some(&entry));
    assert_eq!(after_refresh, Some(entry));
}

#[test]
fn a_window_stays_in_the_results_until_it_actually_closes() {
    let owner = make_launcher();
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, SW_SHOWNOACTIVATE, ShowWindow, WS_POPUP,
    };
    let target = unsafe {
        CreateWindowExW(
            Default::default(),
            windows::core::w!("STATIC"),
            windows::core::w!("document test"),
            WS_POPUP,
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
    unsafe {
        let _ = ShowWindow(target, SW_SHOWNOACTIVATE);
    }
    STATE.with(|state| {
        state.borrow_mut().index.refresh_dynamic(
            &Default::default(),
            &crate::dynamic::Menus {
                all_windows: vec![crate::dynamic::WindowEntry {
                    title: "Document".into(),
                    hwnd: target.0 as isize,
                    process_name: String::new(),
                }],
                ..Default::default()
            },
        );
    });
    type_query("w doc");
    input::close_selected_window();
    let window = STATE.with(|state| state.borrow().window).unwrap();
    super::super::window_close::poll(window);
    let after_request = names();
    unsafe {
        DestroyWindow(target).unwrap();
    }
    super::super::window_close::poll(window);
    let after_close = names();
    destroy_launcher(owner);
    assert_eq!(after_request, ["Document"]);
    assert!(after_close.is_empty());
}

#[test]
fn browse_action_opens_the_folder_even_with_shift_held() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_SHIFT,
    };

    let owner = make_launcher();
    let path = r"C:\waypoint-audit-fixture";
    STATE.with(|state| {
        state.borrow_mut().index.entries = vec![Entry {
            name: "Audit fixture".into(),
            breadcrumb: String::new(),
            path: path.into(),
            action: Action::OpenFolder(OpenMode::NewWindow),
            branch: None,
            azure: None,
        }];
    });
    type_query("Audit");
    action_menu::begin();
    type_query("browse");
    assert_eq!(names(), ["Browse into"]);

    let mut original = [0; 256];
    unsafe { GetKeyboardState(&mut original).unwrap() };
    let mut shift_held = original;
    shift_held[VK_SHIFT.0 as usize] |= 0x80;
    unsafe { SetKeyboardState(&shift_held).unwrap() };
    action_menu::run();
    unsafe { SetKeyboardState(&original).unwrap() };
    let edit = STATE.with(|state| state.borrow().edit).unwrap();
    let query = input::read_text(edit);
    destroy_launcher(owner);

    assert_eq!(query, format!("{path}\\"));
}

#[test]
fn calculation_prefix_list_action_menu_and_alias_list_work_in_the_window() {
    let owner = make_launcher();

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

    // タブが届くまでは、検索語を足しても導入案内が残る (FR-9.17.1)
    STATE.with(|state| state.borrow_mut().tabs_resend_requested = true);
    type_query("t ex");
    assert_eq!(names(), ["No browser tabs received"]);
    type_query("t example");
    assert_eq!(names(), ["No browser tabs received"]);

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
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_CONTROL,
    };
    let mut original_keys = [0; 256];
    unsafe { GetKeyboardState(&mut original_keys).unwrap() };
    let mut control_held = original_keys;
    control_held[VK_CONTROL.0 as usize] |= 0x80;
    unsafe { SetKeyboardState(&control_held).unwrap() };
    action_menu::run();
    unsafe { SetKeyboardState(&original_keys).unwrap() };
    let pending = STATE.with(|state| state.borrow_mut().pending.take());
    assert_eq!(
        pending.map(|entry| entry.action),
        Some(Action::OpenFolder(OpenMode::NewWindow))
    );
    // `al ` の入力は検索語ではないので覚えない (FR-9.5.4)
    assert_eq!(
        STATE.with(|state| state.borrow_mut().pending_pick.take()),
        None
    );

    // 開き方を差し替えても、操作の絞り込み語ではなく元の入力と候補を覚える
    type_query("wp");
    let row = STATE.with(|state| {
        let state = state.borrow();
        state
            .results
            .iter()
            .position(|entry| entry.path == folder.path)
    });
    input::select_at(STATE.with(|state| state.borrow().list), row.unwrap());
    action_menu::begin();
    type_query("powershell");
    action_menu::run();
    let (action, pick) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        (
            state.pending.take().map(|entry| entry.action),
            state.pending_pick.take(),
        )
    });
    assert_eq!(action, Some(Action::OpenInTerminal));
    assert_eq!(pick.as_deref(), Some(":wp\tfolder|e:\\waypoint"));

    // 別名の入力中に候補をダブルクリックしても、別名を検索語として覚えない
    type_query("wp");
    input::select_at(STATE.with(|state| state.borrow().list), row.unwrap());
    alias_edit::begin();
    type_query("wp2");
    input::queue_selected();
    let pick = STATE.with(|state| state.borrow_mut().pending_pick.take());
    assert_eq!(pick, None);
    alias_edit::cancel();

    destroy_launcher(owner);
}

#[test]
fn action_menu_and_alias_edit_clear_copy_feedback_and_alias_edit_cancels_async() {
    let owner = make_launcher();
    let folder = Entry {
        name: "Alpha".into(),
        breadcrumb: String::new(),
        path: r"C:\Alpha".into(),
        action: Action::OpenFolder(OpenMode::Reuse),
        branch: None,
        azure: None,
    };
    STATE.with(|state| {
        state.borrow_mut().index.entries = vec![folder];
    });
    type_query("Alpha");

    // Ctrl+K は copy_feedback を下げ、進行中の Azure 集約検索を退避して閉じるまで守る (#309, #310)
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.copy_feedback = true;
        state.azure_work_items_active = true;
        state.azure_work_item_reply_id = 42;
        state.azure_live_combined = Some(super::super::azure_live::CombinedLiveSearch::new(2));
    });
    action_menu::begin();
    let during_menu = STATE.with(|state| {
        let state = state.borrow();
        (
            state.copy_feedback,
            state.azure_work_items_active,
            state.azure_live_combined.is_some(),
        )
    });
    assert_eq!(during_menu, (false, false, false));

    action_menu::close();
    let after_menu = STATE.with(|state| {
        let state = state.borrow();
        (
            state.azure_work_items_active,
            state.azure_work_item_reply_id,
            state.azure_live_combined.is_some(),
        )
    });
    assert_eq!(after_menu, (true, 42, true));

    // F2 は copy_feedback を下げ、非同期検索と Tab 保留を破棄する (#249, #310)
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.copy_feedback = true;
        state.everything_active = true;
        state.path_tab_pending = Some(r"C:\".into());
        state.previous_query = Some("Alpha".into());
    });
    alias_edit::begin();
    let during_alias = STATE.with(|state| {
        let state = state.borrow();
        (
            state.copy_feedback,
            state.everything_active,
            state.azure_work_items_active,
            state.azure_live_combined.is_some(),
            state.path_tab_pending.is_some(),
            state.previous_query.is_some(),
        )
    });
    alias_edit::cancel();
    destroy_launcher(owner);

    assert_eq!(during_alias, (false, false, false, false, false, false));
}
