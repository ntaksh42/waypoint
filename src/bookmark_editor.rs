//! Edge のお気に入り編集画面 (FR-6.16, `waypoint-settings.exe --bookmarks`) との連携。
//!
//! 常駐部の役目は、Native Messaging host (`waypoint-bookmark-host.exe`) を Edge に
//! 登録することと、Quick Launch から編集画面を起動することだけ。お気に入りの
//! 読み書きは拡張と編集画面の間で完結し、常駐部の表示・検索経路には入らない。

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::{
    GetSidIdentifierAuthority, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
    PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, w};

use crate::browser_tabs::{
    EXTENSION_ID, native_host_manifest_dir, set_native_host_registry, unregister_native_host_at,
};

/// 拡張 (`clients/browser_tabs/extension/bookmarks.js`) が接続する Native Messaging host の名前。
pub const NATIVE_HOST_NAME: &str = "com.ntaksh42.waypoint.bookmarks";
/// 名前付きパイプ名の接頭辞。他ユーザーのプロセスと衝突しないよう後ろに SID を付ける。
pub const PIPE_NAME_PREFIX: &str = "waypoint-bookmarks";
/// 1 フレームの上限。拡張が送るお気に入り全体のスナップショットが収まる大きさにする。
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;
/// 編集画面を開くときに `waypoint-settings.exe` へ渡す引数。
pub const SETTINGS_ARGUMENT: &str = "--bookmarks";

const HOST_EXE: &str = "waypoint-bookmark-host.exe";
// 対象は Edge だけ (FR-6.17)。Chrome には登録しない
const EDGE_NATIVE_HOST_KEY: PCWSTR =
    w!(r"Software\Microsoft\Edge\NativeMessagingHosts\com.ntaksh42.waypoint.bookmarks");

/// 指定した SID に対応する名前付きパイプのパス。C# 側の `ProtocolConstants.PipeNameForSid` と揃える。
pub fn pipe_path_for_sid(sid: &str) -> String {
    format!(r"\\.\pipe\{PIPE_NAME_PREFIX}-{sid}")
}

/// 現在のユーザー専用の名前付きパイプのパスを返す。
pub fn pipe_path() -> std::io::Result<String> {
    Ok(pipe_path_for_sid(&current_user_sid()?))
}

/// 現在のプロセスのトークンからユーザー SID 文字列 (`S-1-5-...`) を組み立てる。
pub fn current_user_sid() -> std::io::Result<String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(std::io::Error::other)?;
    let result = read_token_user_sid(token);
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

fn read_token_user_sid(token: HANDLE) -> std::io::Result<String> {
    let mut needed = 0u32;
    let first = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    if let Err(error) = first
        && error.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult()
    {
        return Err(std::io::Error::other(error));
    }
    let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buffer = vec![0u64; words];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .map_err(std::io::Error::other)?;

    let user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
    format_sid(user.User.Sid)
}

fn format_sid(sid: PSID) -> std::io::Result<String> {
    if sid.0.is_null() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "token user SID is null",
        ));
    }
    let revision = unsafe { *sid.0.cast::<u8>() };
    let authority_bytes = unsafe { (*GetSidIdentifierAuthority(sid)).Value };
    let authority = u64::from_be_bytes([
        0,
        0,
        authority_bytes[0],
        authority_bytes[1],
        authority_bytes[2],
        authority_bytes[3],
        authority_bytes[4],
        authority_bytes[5],
    ]);
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    let mut text = format!("S-{revision}-{authority}");
    for index in 0..count {
        let sub = unsafe { *GetSidSubAuthority(sid, u32::from(index)) };
        text.push('-');
        text.push_str(&sub.to_string());
    }
    Ok(text)
}

/// Native Messaging host を現在のユーザーの Edge に登録する。
///
/// タブ検索の host (`browser_tabs::register_native_host`) と同じく、常駐部の起動時に
/// manifest を書き、レジストリから参照させる。host の exe が無ければ何もしない。
pub fn register_native_host() -> std::io::Result<()> {
    let host_exe = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join(HOST_EXE))
        .filter(|path| path.is_file())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, HOST_EXE))?;
    let directory = native_host_manifest_dir()?;
    std::fs::create_dir_all(&directory)?;
    let manifest_path = directory.join(format!("{NATIVE_HOST_NAME}.json"));
    std::fs::write(&manifest_path, native_host_manifest(&host_exe))?;
    set_native_host_registry(EDGE_NATIVE_HOST_KEY, &manifest_path)
}

/// Native Messaging host の登録と manifest を、現在のインストール所有分だけ削除する。
pub fn unregister_native_host() -> std::io::Result<()> {
    let host_exe = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join(HOST_EXE))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, HOST_EXE))?;
    let manifest_dir = native_host_manifest_dir()?;
    unregister_native_host_at(&[EDGE_NATIVE_HOST_KEY], &host_exe, &manifest_dir);
    Ok(())
}

fn native_host_manifest(host_exe: &Path) -> Vec<u8> {
    serde_json::to_vec_pretty(&serde_json::json!({
        "name": NATIVE_HOST_NAME,
        "description": "Waypoint bookmark editor bridge",
        "path": host_exe,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
    }))
    .expect("native host manifest is serializable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_host_manifest_limits_access_to_the_bundled_extension() {
        let manifest = native_host_manifest(Path::new(r"C:\waypoint-bookmark-host.exe"));
        let json: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(json["name"], NATIVE_HOST_NAME);
        assert_eq!(json["path"], r"C:\waypoint-bookmark-host.exe");
        assert_eq!(json["type"], "stdio");
        assert_eq!(
            json["allowed_origins"],
            serde_json::json!([format!("chrome-extension://{EXTENSION_ID}/")])
        );
    }

    #[test]
    fn host_name_matches_the_registry_key() {
        let key = unsafe { EDGE_NATIVE_HOST_KEY.to_string() }.unwrap();
        assert!(key.ends_with(NATIVE_HOST_NAME));
        assert!(key.starts_with(r"Software\Microsoft\Edge\"));
    }

    #[test]
    fn pipe_path_includes_user_sid() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"));
        assert_eq!(
            pipe_path_for_sid("S-1-5-21-1-2-3-1001"),
            r"\\.\pipe\waypoint-bookmarks-S-1-5-21-1-2-3-1001"
        );
        assert_eq!(pipe_path().unwrap(), pipe_path_for_sid(&sid));
    }
}
