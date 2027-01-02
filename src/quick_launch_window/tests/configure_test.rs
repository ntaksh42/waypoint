use super::super::configure::{configure_config_items, configure_dynamic, install_index};
use super::super::{STATE, State};
use super::super::{input, search};
use crate::config::Config;
use crate::dynamic::Menus;
use crate::quick_launch::{Action, Entry};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
use windows::core::{PCWSTR, w};

fn hidden_control(class: PCWSTR, text: PCWSTR) -> HWND {
    unsafe {
        CreateWindowExW(
            Default::default(),
            class,
            text,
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
    }
}

fn passive_refreshes() -> [fn(&Config, &Menus); 4] {
    [
        configure_dynamic,
        configure_config_items,
        |config, menus| install_index(Default::default(), config, menus),
        |_, _| {
            let window = STATE.with(|state| state.borrow().window.unwrap());
            super::super::window_close::poll(window);
        },
    ]
}

#[test]
fn passive_index_refreshes_keep_pending_and_displayed_azure_live_searches() {
    let window = hidden_control(w!("EDIT"), w!(""));
    let result = Entry {
        name: "Live result".into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::ReplaceQuery("az live result".into()),
        branch: None,
        azure: None,
    };
    let mut matches = Vec::new();
    for refresh in passive_refreshes() {
        for shown in [false, true] {
            STATE.with(|state| {
                *state.borrow_mut() = State {
                    window: Some(window),
                    azure_work_items_active: !shown,
                    azure_work_item_reply_id: 7,
                    azure_live_shown: shown,
                    results: vec![result.clone()],
                    pending_window_closes: vec![
                        super::super::window_close::PendingWindowClose::new(
                            window.0 as isize,
                            None,
                        ),
                    ],
                    ..State::default()
                };
            });
            refresh(&Config::default(), &Menus::default());
            matches.push(STATE.with(|state| {
                let state = state.borrow();
                state.azure_work_items_active != shown
                    && state.azure_live_shown == shown
                    && state.azure_work_item_reply_id == 7
                    && state.results.as_slice() == std::slice::from_ref(&result)
            }));
        }
    }

    STATE.with(|state| *state.borrow_mut() = State::default());
    unsafe { DestroyWindow(window).unwrap() };
    assert_eq!(matches, [true; 8]);
}

#[test]
fn passive_index_refreshes_keep_the_current_everything_query_and_results() {
    let window = hidden_control(w!("EDIT"), w!("f example"));
    let result = Entry {
        name: "example.txt".into(),
        breadcrumb: String::new(),
        path: r"C:\example.txt".into(),
        action: Action::OpenWithDefaultHandler,
        branch: None,
        azure: None,
    };
    let mut matches = Vec::new();
    for refresh in passive_refreshes() {
        STATE.with(|state| {
            *state.borrow_mut() = State {
                window: Some(window),
                edit: Some(window),
                everything_active: true,
                everything_reply_id: 100,
                results: vec![result.clone()],
                pending_window_closes: vec![super::super::window_close::PendingWindowClose::new(
                    window.0 as isize,
                    None,
                )],
                ..State::default()
            };
        });
        refresh(&Config::default(), &Menus::default());
        matches.push(STATE.with(|state| {
            let state = state.borrow();
            state.everything_active
                && state.everything_reply_id == 100
                && state.results.as_slice() == std::slice::from_ref(&result)
        }));
    }

    STATE.with(|state| *state.borrow_mut() = State::default());
    unsafe { DestroyWindow(window).unwrap() };
    assert_eq!(matches, [true; 4]);
}

#[test]
fn passive_index_refreshes_keep_the_selected_candidate() {
    let edit = hidden_control(w!("EDIT"), w!("project"));
    let list = hidden_control(w!("LISTBOX"), w!(""));
    let config: Config = serde_json::from_str(
        r#"{"items":[
            {"type":"folder","name":"Project A","path":"C:\\a"},
            {"type":"folder","name":"Project B","path":"C:\\b"}
        ]}"#,
    )
    .unwrap();
    let menus = Menus::default();
    STATE.with(|state| {
        *state.borrow_mut() = State {
            window: Some(edit),
            edit: Some(edit),
            list: Some(list),
            ..State::default()
        };
    });
    configure_config_items(&config, &menus);
    input::select_at(Some(list), 1);
    let selected = input::selected_entry().expect("second search result");
    let mut kept = Vec::new();
    for refresh in passive_refreshes().into_iter().take(3) {
        input::select_at(Some(list), 1);
        refresh(&config, &menus);
        kept.push(input::selected_entry().as_ref() == Some(&selected));
    }

    STATE.with(|state| *state.borrow_mut() = State::default());
    unsafe {
        DestroyWindow(list).unwrap();
        DestroyWindow(edit).unwrap();
    }
    assert_eq!(kept, [true; 3]);
}

#[test]
fn refreshing_browser_tabs_keeps_the_selected_tab_after_its_title_changes() {
    use crate::browser_tabs::{Browser, Tab};

    let tabs = |second_title: &str| {
        [(1, "A"), (2, second_title)]
            .into_iter()
            .map(|(id, title)| Tab {
                id,
                window_id: 1,
                title: title.into(),
                url: format!("https://example.com/{id}"),
                source: None,
            })
            .collect()
    };
    super::super::replace_browser_tabs(Browser::Chrome, None, tabs("B"));
    let edit = hidden_control(w!("EDIT"), w!("t "));
    let list = hidden_control(w!("LISTBOX"), w!(""));
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.window = Some(edit);
        state.edit = Some(edit);
        state.list = Some(list);
    });
    STATE.with(search::update_results);
    input::select_at(Some(list), 1);
    let selected = input::selected_entry().expect("second tab");
    super::super::replace_browser_tabs(Browser::Chrome, None, tabs("B updated"));
    let after = input::selected_entry().expect("selected tab after refresh");

    STATE.with(|state| *state.borrow_mut() = State::default());
    unsafe {
        DestroyWindow(list).unwrap();
        DestroyWindow(edit).unwrap();
    }
    assert_eq!(after.action, selected.action);
    assert_eq!(after.name, "B updated");
}

#[test]
fn update_results_clears_copy_feedback_and_updates_badge_across_all_modes() {
    let cases = [
        (w!("f foo"), Some("FILES")),
        (w!("al "), Some("ALIASES")),
        (w!("k foo"), Some("KILL")),
        (w!("vs foo"), Some("WORKSPACES")),
        (w!("cs foo"), Some("SESSIONS")),
        (w!("az wit foo"), Some("AZURE DEVOPS")),
        (w!("az optimize"), Some("AZURE DEVOPS")),
        (w!("foo"), None),
    ];
    let list = hidden_control(w!("LISTBOX"), w!(""));
    let mut outcomes = Vec::new();
    for (query, expected_badge) in cases {
        let edit = hidden_control(w!("EDIT"), query);
        STATE.with(|state| {
            *state.borrow_mut() = State {
                window: Some(edit),
                edit: Some(edit),
                list: Some(list),
                copy_feedback: true,
                process_snapshot: Some(crate::quick_launch::Snapshot::new(Vec::new())),
                ..State::default()
            };
        });
        STATE.with(search::update_results);
        outcomes.push(STATE.with(|state| {
            let state = state.borrow();
            (!state.copy_feedback, state.badge == expected_badge)
        }));
        unsafe { DestroyWindow(edit).unwrap() };
    }
    STATE.with(|state| *state.borrow_mut() = State::default());
    unsafe { DestroyWindow(list).unwrap() };
    assert_eq!(outcomes, [(true, true); 8]);
}
