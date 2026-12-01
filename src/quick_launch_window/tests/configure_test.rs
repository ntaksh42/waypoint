use super::super::{STATE, State};

#[test]
fn passive_index_refreshes_keep_pending_and_displayed_azure_live_searches() {
    use super::super::configure::{configure_config_items, configure_dynamic, install_index};
    use crate::config::Config;
    use crate::dynamic::Menus;
    use crate::quick_launch::{Action, Entry};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
    use windows::core::w;

    let window = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!(""),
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
    let refresh: [fn(&Config, &Menus); 4] = [
        configure_dynamic,
        configure_config_items,
        |config, menus| install_index(Default::default(), config, menus),
        |_, _| {
            let window = STATE.with(|state| state.borrow().window.unwrap());
            super::super::window_close::poll(window);
        },
    ];
    let result = Entry {
        name: "Live result".into(),
        breadcrumb: String::new(),
        path: String::new(),
        action: Action::ReplaceQuery("az live result".into()),
        branch: None,
        azure: None,
    };
    let mut matches = Vec::new();
    for refresh in refresh {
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
