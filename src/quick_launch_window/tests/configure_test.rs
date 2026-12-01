use super::super::configure::{configure_config_items, configure_dynamic, install_index};
use super::super::{STATE, State};
use crate::config::Config;
use crate::dynamic::Menus;
use crate::quick_launch::{Action, Entry};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
use windows::core::{PCWSTR, w};

fn hidden_edit(text: PCWSTR) -> HWND {
    unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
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
    let window = hidden_edit(w!(""));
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
                    pending_window_closes: vec![window.0 as isize],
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
    let window = hidden_edit(w!("f example"));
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
                pending_window_closes: vec![window.0 as isize],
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
