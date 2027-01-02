use super::*;

#[test]
fn only_requests_with_a_known_browser_connection_can_follow_a_moved_tab() {
    let mut target = TabTarget {
        browser: Browser::Edge,
        tab_id: 7,
        window_id: 9,
        url: "https://example.test/".into(),
        source: None,
        focus_only: false,
    };
    let broadcast = serde_json::to_value(FocusRequest::from(&target)).unwrap();
    assert_eq!(broadcast["focusOnly"], false);

    target.source = Some(crate::window_instance::WindowInstance { hwnd: 1, cookie: 2 });
    let directed = serde_json::to_value(FocusRequest::from(&target)).unwrap();
    assert_eq!(directed["focusOnly"], true);
    assert_eq!(directed["tabId"], 7);
    assert_eq!(directed["windowId"], 9);
}

#[test]
fn parses_a_tab_snapshot_without_persisting_extra_fields() {
    let json = br#"{
            "type":"tabs", "browser":"chrome", "tabs":[
                {"id":7,"windowId":3,"title":"Waypoint","url":"https://example.test/","favIconUrl":"https://example.test/icon"}
            ]
        }"#;
    let (browser, tabs) = parse_snapshot(json).unwrap();
    assert_eq!(browser, Browser::Chrome);
    assert_eq!(tabs[0].title, "Waypoint");
    assert_eq!(tabs[0].url, "https://example.test/");
}

#[test]
fn rejects_non_tab_messages_and_invalid_tab_ids() {
    assert!(parse_snapshot(br#"{"type":"focus","browser":"edge","tabs":[]}"#).is_none());
    let (_, tabs) =
        parse_snapshot(br#"{"type":"tabs","browser":"edge","tabs":[{"id":-1,"windowId":1}]}"#)
            .unwrap();
    assert!(tabs.is_empty());
}

#[test]
fn rejects_an_oversized_snapshot_before_json_parsing() {
    assert!(parse_snapshot(&vec![b' '; MAX_SNAPSHOT_BYTES + 1]).is_none());
}

#[test]
fn native_host_manifest_limits_access_to_the_bundled_extension() {
    let manifest = native_host_manifest(Path::new(r"C:\waypoint-tab-host.exe"));
    let json: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(json["name"], NATIVE_HOST_NAME);
    assert_eq!(json["path"], r"C:\waypoint-tab-host.exe");
    assert_eq!(
        json["allowed_origins"],
        serde_json::json!([format!("chrome-extension://{EXTENSION_ID}/")])
    );
}

#[test]
fn setup_guide_is_bundled_next_to_the_extension() {
    assert_eq!(
        setup_guide_path(Path::new(r"C:\Program Files\waypoint\waypoint.exe")),
        PathBuf::from(r"C:\Program Files\waypoint\browser-tabs\setup.html")
    );
}

unsafe extern "system" fn test_wndproc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe { windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[test]
fn request_focus_ignores_unknown_and_stale_sources_even_when_a_host_exists() {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, RegisterClassW, WNDCLASSW, WS_OVERLAPPED,
    };
    let (live, stale) = unsafe {
        let instance = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSW {
            lpfnWndProc: Some(test_wndproc),
            hInstance: instance.into(),
            lpszClassName: HOST_WINDOW_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&class);
        let make = || {
            CreateWindowExW(
                Default::default(),
                HOST_WINDOW_CLASS,
                w!("test"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .unwrap()
        };
        let live = make();
        let temp = make();
        let stale = crate::window_instance::WindowMarker::attach(temp)
            .unwrap()
            .0;
        let _ = DestroyWindow(temp);
        (live, stale)
    };
    let target = |source| TabTarget {
        browser: Browser::Edge,
        tab_id: 1,
        window_id: 1,
        url: "https://example.test/".into(),
        source,
        focus_only: false,
    };
    assert!(!request_focus(&target(None)));
    assert!(!request_focus(&target(Some(stale))));
    unsafe {
        let _ = DestroyWindow(live);
    }
}

#[test]
fn manifest_ownership_check_matches_host_exe_case_insensitively() {
    let exe = Path::new(r"C:\Apps\waypoint\waypoint-tab-host.exe");
    assert!(manifest_targets_host_exe(
        &native_host_manifest(Path::new(r"c:\apps\WAYPOINT\waypoint-tab-host.exe")),
        exe
    ));
    assert!(!manifest_targets_host_exe(
        &native_host_manifest(Path::new(r"D:\other\waypoint-tab-host.exe")),
        exe
    ));
    assert!(!manifest_targets_host_exe(br#"{"name":"x"}"#, exe));
    assert!(!manifest_targets_host_exe(b"not json", exe));
}
