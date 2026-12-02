use super::activate_window;
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, IsIconic, SW_MINIMIZE, ShowWindow, WS_POPUP,
};
use windows::core::w;

#[test]
fn failed_sta_initialization_does_not_uninitialize_com_owned_by_the_caller() {
    use super::ComGuard;
    use windows::Win32::Foundation::{S_FALSE, S_OK};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    std::thread::spawn(|| unsafe {
        assert_eq!(CoInitializeEx(None, COINIT_MULTITHREADED), S_OK);
        drop(ComGuard::new());

        let next = CoInitializeEx(None, COINIT_MULTITHREADED);
        if next.is_ok() {
            CoUninitialize();
        }
        if next == S_FALSE {
            CoUninitialize();
        }
        assert_eq!(next, S_FALSE);
    })
    .join()
    .unwrap();
}

#[test]
fn activating_unresponsive_minimized_window_does_not_wait() {
    let (created, window) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let owner = std::thread::spawn(move || unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Waypoint activation test"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
        assert!(IsIconic(hwnd).as_bool());
        created.send(hwnd.0 as isize).unwrap();
        // 復元要求を処理しない相手を再現する。失敗時も解放して終了する。
        released.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = DestroyWindow(hwnd);
    });
    let raw = window.recv_timeout(Duration::from_secs(5)).unwrap();
    let (done, completed) = mpsc::channel();
    let caller = std::thread::spawn(move || {
        activate_window(HWND(raw as *mut _));
        done.send(()).unwrap();
    });
    let result = completed.recv_timeout(Duration::from_millis(250));
    release.send(()).unwrap();
    owner.join().unwrap();
    caller.join().unwrap();
    assert!(result.is_ok(), "activation waited for the target window");
}

#[test]
fn activating_responsive_minimized_window_restores_it() {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    let (created, window) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let (restored, restoration) = mpsc::channel();
    let owner = std::thread::spawn(move || unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Waypoint restore test"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
        assert!(IsIconic(hwnd).as_bool());
        created.send(hwnd.0 as isize).unwrap();
        let mut reported = false;
        while finished.try_recv().is_err() {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            if !reported && !IsIconic(hwnd).as_bool() {
                restored.send(()).unwrap();
                reported = true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = DestroyWindow(hwnd);
    });
    let raw = window.recv_timeout(Duration::from_secs(5)).unwrap();
    activate_window(HWND(raw as *mut _));
    let result = restoration.recv_timeout(Duration::from_secs(5));
    finish.send(()).unwrap();
    owner.join().unwrap();
    assert!(result.is_ok(), "target window was not restored");
}

#[test]
fn only_http_urls_are_treated_as_web_urls() {
    use super::is_web_url;
    assert!(is_web_url("https://example.com/"));
    assert!(is_web_url("HTTP://example.com/"));
    assert!(!is_web_url("file:///C:/Windows/System32/calc.exe"));
    assert!(!is_web_url("ms-msdt:/id PCWDiagnostic"));
    assert!(!is_web_url("javascript:alert(1)"));
    assert!(!is_web_url(r"\\attacker\share\x.lnk"));
    assert!(!is_web_url(""));
}

#[test]
fn activating_window_with_modal_dialog_focuses_dialog() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        EnableWindow, GetActiveWindow, SetActiveWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOW, WS_OVERLAPPEDWINDOW};
    unsafe {
        let create = |title: &str, owner| {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                &windows::core::HSTRING::from(title),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                200,
                100,
                owner,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let main = create("Waypoint modal owner test", None);
        let dialog = create("Waypoint modal dialog test", Some(main));
        let launcher = create("Waypoint foreground test", None);
        let _ = ShowWindow(main, SW_SHOW);
        let _ = EnableWindow(main, false);
        let _ = ShowWindow(dialog, SW_SHOW);
        let _ = ShowWindow(launcher, SW_SHOW);
        // スレッド内のアクティブ窓だけを切り替え、前面化権限を必要としないようにする。
        super::activate_window_with(main, |target| {
            let _ = SetActiveWindow(target);
        });
        let active = GetActiveWindow();
        let _ = DestroyWindow(launcher);
        let _ = DestroyWindow(dialog);
        let _ = EnableWindow(main, true);
        let _ = DestroyWindow(main);
        assert_eq!(active, dialog, "modal dialog did not receive activation");
    }
}
