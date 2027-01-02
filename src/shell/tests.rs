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

#[test]
fn escape_wt_arg_escapes_semicolons() {
    assert_eq!(
        super::launch::escape_wt_arg(r"C:\a;new-tab;b"),
        r"C:\a\;new-tab\;b"
    );
    assert_eq!(super::launch::escape_wt_arg(r"C:\plain"), r"C:\plain");
}

#[test]
fn wt_command_escapes_semicolons_in_all_arguments() {
    let cmd = super::launch::wt_command(
        r"C:\dir;split",
        std::path::Path::new(r"C:\pwsh;7\pwsh.exe"),
        Some("& echo 'a;b'"),
    );
    let args: Vec<_> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec![
            "-d",
            r"C:\dir\;split",
            r"C:\pwsh\;7\pwsh.exe",
            "-NoExit",
            "-Command",
            r"& echo 'a\;b'",
        ]
    );
}

#[test]
fn open_terminal_rejects_a_regular_file() {
    let file = std::env::temp_dir().join("waypoint_open_terminal_file.txt");
    std::fs::write(&file, "").unwrap();
    let err = super::open_terminal(file.to_str().unwrap()).unwrap_err();
    let _ = std::fs::remove_file(&file);
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn batch_editor_local_shim_with_metacharacters_is_passed_literally() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let base = std::env::temp_dir().join(format!("waypoint_local_shim_{id:x}"));
    let folder = base.join("a&b");
    std::fs::create_dir_all(&folder).unwrap();
    let shim = base.join("editor %OS% & ^1.cmd");
    let report = base.join("report.txt");
    std::fs::write(
        &shim,
        format!(
            "@echo off\r\necho %~1> \"{}\"\r\ncd >> \"{}\"\r\n",
            report.display(),
            report.display()
        ),
    )
    .unwrap();

    let output = super::launch::batch_editor(&shim, folder.to_str().unwrap())
        .output()
        .unwrap();
    let text = std::fs::read_to_string(&report).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&base);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("."));
    assert_eq!(lines.next(), Some(folder.to_str().unwrap()));
    assert_eq!(lines.next(), None, "余計なコマンドが実行された: {text}");
}
