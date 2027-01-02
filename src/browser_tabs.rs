//! Chrome / Edge 拡張とのタブ一覧連携。
//!
//! タブの取得は拡張側、検索は Quick Launch のメモリ上で行う。常駐部は
//! タブ一覧を永続化せず、Native Messaging host から届いたスナップショットだけを持つ。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, FindWindowExW, PostMessageW, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_APP, WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

/// Native Messaging host から常駐部へ送る、タブ一覧の `WM_COPYDATA::dwData`。
pub const SNAPSHOT_COPYDATA: usize = 0x5750_5442;
/// 常駐部から Native Messaging host へ送る、タブ前面化要求の `WM_COPYDATA::dwData`。
pub const FOCUS_COPYDATA: usize = 0x5750_5446;
/// 常駐部から Native Messaging host へ送る、直近のタブ一覧の再送要求。
///
/// 拡張はタブが変わったときしか一覧を送らないため、常駐部が再起動すると
/// (MSI の更新を含む) 次にタブを触るまで `t ` が 0 件のままになる。
/// 再起動後にこれを投げ、host が控えている最後の一覧を送り直させる。
pub const RESEND_MESSAGE: u32 = WM_APP + 1;
/// 常駐部から Native Messaging host へ送る、タブ一覧の取り直し要求。
///
/// `RESEND_MESSAGE` は host が控えている前回の一覧を送るだけなので、拡張が
/// 送り損ねた変化は直らない。こちらは host から拡張へ `chrome.tabs.query` を
/// やり直させる。Quick Launch を開くたびに投げる。
pub const REFRESH_MESSAGE: u32 = WM_APP + 2;
/// Native Messaging host が作る非表示ウィンドウのクラス名。
pub const HOST_WINDOW_CLASS: PCWSTR = w!("WaypointTabHostWindow");
/// Native Messaging と `WM_COPYDATA` の双方で受け入れる最大ペイロードサイズ。
/// Chromium のブラウザ → host 上限 (64 MiB) の内側に収めつつ、タブ数が多い
/// 環境でも通常の JSON スナップショットが切り捨てられないよう余裕を取る。
pub const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;

const NATIVE_HOST_NAME: &str = "com.ntaksh42.waypoint.tabs";
/// 同梱の拡張 (Waypoint Tab Bridge) の ID。お気に入り編集の host も同じ拡張から接続される。
pub(crate) const EXTENSION_ID: &str = "fllmalpfkkdholloicheiplekihkkjeo";
const CHROME_NATIVE_HOST_KEY: PCWSTR =
    w!(r"Software\Google\Chrome\NativeMessagingHosts\com.ntaksh42.waypoint.tabs");
const EDGE_NATIVE_HOST_KEY: PCWSTR =
    w!(r"Software\Microsoft\Edge\NativeMessagingHosts\com.ntaksh42.waypoint.tabs");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Browser {
    Chrome,
    Edge,
}

impl Browser {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
        }
    }
}

/// 拡張が送る、現在開いている 1 タブ。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: i32,
    pub window_id: i32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(skip)]
    pub source: Option<crate::window_instance::WindowInstance>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    #[serde(rename = "type")]
    kind: String,
    browser: Browser,
    tabs: Vec<Tab>,
}

/// タブを前面化するため、検索結果に保持する識別子。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabTarget {
    pub browser: Browser,
    pub tab_id: i32,
    pub window_id: i32,
    /// Native Messaging host が停止している場合に開く URL。メモリ内だけに保持する。
    pub url: String,
    #[serde(skip)]
    pub source: Option<crate::window_instance::WindowInstance>,
    #[serde(skip)]
    pub focus_only: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FocusRequest {
    #[serde(rename = "type")]
    kind: &'static str,
    browser: Browser,
    tab_id: i32,
    window_id: i32,
    focus_only: bool,
}

impl From<&TabTarget> for FocusRequest {
    fn from(target: &TabTarget) -> Self {
        Self {
            kind: "focus",
            browser: target.browser,
            tab_id: target.tab_id,
            window_id: target.window_id,
            // 接続元が確定していれば、移動前のウィンドウ番号で弾かない。
            focus_only: target.focus_only || target.source.is_some(),
        }
    }
}

/// 拡張からの JSON スナップショットを検証して返す。
///
/// `WM_COPYDATA` は同一デスクトップ上の別プロセスからも送れるため、受信側でも
/// 件数と必須 ID を確認する。URL とタイトルはメモリだけに置き、保存しない。
pub fn parse_snapshot(bytes: &[u8]) -> Option<(Browser, Vec<Tab>)> {
    const MAX_TABS: usize = 5_000;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return None;
    }
    let snapshot: Snapshot = serde_json::from_slice(bytes).ok()?;
    if snapshot.kind != "tabs" || snapshot.tabs.len() > MAX_TABS {
        return None;
    }
    let tabs = snapshot
        .tabs
        .into_iter()
        .filter(|tab| tab.id >= 0 && tab.window_id >= 0)
        .collect();
    Some((snapshot.browser, tabs))
}

/// Native Messaging host を現在のユーザーの Chrome / Edge に登録する。
///
/// host 自体はブラウザが標準入出力付きで起動するため、waypoint からは起動しない。
/// 登録だけを常駐部の起動時に済ませ、PowerShell を実行する手順を不要にする。
pub fn register_native_host() -> std::io::Result<()> {
    let host_exe = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join("waypoint-tab-host.exe"))
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "waypoint-tab-host.exe")
        })?;
    let manifest_path = native_host_manifest_path()?;
    let manifest = native_host_manifest(&host_exe);
    std::fs::create_dir_all(
        manifest_path
            .parent()
            .expect("native host manifest always has a parent"),
    )?;
    std::fs::write(&manifest_path, manifest)?;

    for key_path in [CHROME_NATIVE_HOST_KEY, EDGE_NATIVE_HOST_KEY] {
        set_native_host_registry(key_path, &manifest_path)?;
    }
    Ok(())
}

/// インストーラー完了後に表示する、拡張の導入案内を開く。
pub fn open_setup_guide() -> std::io::Result<()> {
    let guide = setup_guide_path(&std::env::current_exe()?);
    crate::shell::open_shell_item(&guide.to_string_lossy())
}

fn native_host_manifest_path() -> std::io::Result<PathBuf> {
    Ok(native_host_manifest_dir()?.join(format!("{NATIVE_HOST_NAME}.json")))
}

/// Native Messaging host の manifest を置くディレクトリ (`%LOCALAPPDATA%\waypoint\browser-tabs`)。
pub(crate) fn native_host_manifest_dir() -> std::io::Result<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "LOCALAPPDATA"))?;
    Ok(local_app_data.join("waypoint").join("browser-tabs"))
}

fn setup_guide_path(waypoint_exe: &Path) -> PathBuf {
    waypoint_exe
        .parent()
        .expect("waypoint executable always has a parent")
        .join("browser-tabs")
        .join("setup.html")
}

fn native_host_manifest(host_exe: &Path) -> Vec<u8> {
    serde_json::to_vec_pretty(&serde_json::json!({
        "name": NATIVE_HOST_NAME,
        "description": "Waypoint browser tab bridge",
        "path": host_exe,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
    }))
    .expect("native host manifest is serializable")
}

pub(crate) fn set_native_host_registry(
    key_path: PCWSTR,
    manifest_path: &Path,
) -> std::io::Result<()> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_path,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(std::io::Error::other)?;
    }

    let path = windows::core::HSTRING::from(manifest_path.to_string_lossy().as_ref());
    let bytes =
        unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), (path.len() + 1) * 2) };
    let result = unsafe { RegSetValueExW(key, PCWSTR::null(), None, REG_SZ, Some(bytes)) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    result.ok().map_err(std::io::Error::other)
}

/// Native Messaging host の登録と manifest を、現在のインストール所有分だけ削除する。
/// `%LOCALAPPDATA%\waypoint\browser-tabs` は空の場合のみ削除し、`%APPDATA%\waypoint` は触らない。
pub fn unregister_native_host() -> std::io::Result<()> {
    let host_exe = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join("waypoint-tab-host.exe"))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "waypoint-tab-host.exe")
        })?;
    let manifest_dir = native_host_manifest_dir()?;
    unregister_native_host_at(
        &[CHROME_NATIVE_HOST_KEY, EDGE_NATIVE_HOST_KEY],
        &host_exe,
        &manifest_dir,
    );
    Ok(())
}

/// 指定したキー群の manifest の `"path"` が `expected_host_exe` を指す場合のみ削除する。
pub(crate) fn unregister_native_host_at(
    key_paths: &[PCWSTR],
    expected_host_exe: &Path,
    manifest_dir: &Path,
) {
    let mut owned_keys = Vec::new();
    let mut owned_manifests = Vec::new();
    for &key_path in key_paths {
        let Some(manifest_path) = read_default_registry_string(key_path) else {
            continue;
        };
        let manifest_path = PathBuf::from(manifest_path);
        let Ok(bytes) = std::fs::read(&manifest_path) else {
            continue;
        };
        if !manifest_targets_host_exe(&bytes, expected_host_exe) {
            continue;
        }
        owned_keys.push(key_path);
        if !owned_manifests.contains(&manifest_path) {
            owned_manifests.push(manifest_path);
        }
    }
    for key_path in owned_keys {
        let _ = delete_registry_key(key_path);
    }
    for manifest_path in owned_manifests {
        let _ = std::fs::remove_file(&manifest_path);
    }
    let _ = std::fs::remove_dir(manifest_dir);
}

fn manifest_targets_host_exe(manifest_bytes: &[u8], expected_host_exe: &Path) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(manifest_bytes) else {
        return false;
    };
    value
        .get("path")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|p| p.to_lowercase() == expected_host_exe.to_string_lossy().to_lowercase())
}

fn read_default_registry_string(key_path: PCWSTR) -> Option<String> {
    let mut key = HKEY::default();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key_path, None, KEY_READ, &mut key) };
    if rc.is_err() {
        return None;
    }
    let value = crate::autostart::read_reg_sz(key, PCWSTR::null());
    unsafe {
        let _ = RegCloseKey(key);
    }
    value
}

fn delete_registry_key(key_path: PCWSTR) -> std::io::Result<()> {
    let rc = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key_path) };
    if rc == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        rc.ok().map_err(std::io::Error::other)
    }
}

/// 接続元が検証済みの Native Messaging host にだけ前面化要求を送る。
/// 接続元が不明または無効なら `false` を返し、呼び出し側の URL フォールバックを生かす。
pub fn request_focus(target: &TabTarget) -> bool {
    let Some(source) = target.source else {
        return false;
    };
    if !source.is_current() {
        return false;
    }
    let Ok(payload) = serde_json::to_vec(&FocusRequest::from(target)) else {
        return false;
    };
    let copy_data = COPYDATASTRUCT {
        dwData: FOCUS_COPYDATA,
        cbData: payload.len() as u32,
        lpData: payload.as_ptr().cast_mut().cast(),
    };
    // 前面化は host → ブラウザ → 拡張の順に非同期で届き、ブラウザには
    // 前面化の権限が無い。ユーザー操作に由来する今のうちに許可しておく
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    send_focus(HWND(source.hwnd as *mut _), &copy_data)
}

fn send_focus(host: HWND, copy_data: &COPYDATASTRUCT) -> bool {
    unsafe {
        SendMessageTimeoutW(
            host,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM((copy_data as *const COPYDATASTRUCT) as isize),
            SMTO_ABORTIFHUNG,
            100,
            None,
        )
        .0 != 0
    }
}

/// 起動中の全 Native Messaging host に、直近のタブ一覧の再送を頼む。
///
/// `PostMessage` なので待たない。一覧は host から `WM_COPYDATA` で非同期に届く。
pub fn request_resend() {
    post_to_hosts(RESEND_MESSAGE);
}

/// 起動中の全 Native Messaging host に、拡張からタブ一覧を取り直すよう頼む。
///
/// 窓の列挙を UI スレッドに載せないよう、Quick Launch の表示時は別スレッドから呼ぶ。
/// 一覧は拡張 → host → 常駐部の順に `WM_COPYDATA` で非同期に届く。
pub fn request_refresh() {
    post_to_hosts(REFRESH_MESSAGE);
}

fn post_to_hosts(message: u32) {
    let mut previous = None;
    loop {
        let Ok(host) = (unsafe { FindWindowExW(None, previous, HOST_WINDOW_CLASS, None) }) else {
            break;
        };
        if host.0.is_null() {
            break;
        }
        unsafe {
            let _ = PostMessageW(Some(host), message, WPARAM(0), LPARAM(0));
        }
        previous = Some(host);
    }
}

#[cfg(test)]
#[path = "browser_tabs_test.rs"]
mod tests;
