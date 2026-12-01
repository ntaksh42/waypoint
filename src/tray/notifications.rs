//! 常駐部が自分で行った変更をトレイ通知で知らせる。

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFY_ICON_INFOTIP_FLAGS, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};

pub(super) fn show_optimization_result(hwnd: HWND, saved: bool, message: &str) {
    let level = if saved { NIIF_INFO } else { NIIF_WARNING };
    show(hwnd, level, "Azure DevOps optimization", message);
}

/// 存在しない項目を自動削除したことを知らせる (FR-7.8)。
pub(super) fn show_pruned_items(hwnd: HWND, message: &str) {
    show(hwnd, NIIF_WARNING, "Missing items removed", message);
}

pub(super) fn show_favorite_save_failure(hwnd: HWND, kind: std::io::ErrorKind) {
    let message = if kind == std::io::ErrorKind::TimedOut {
        "Settings are being saved. Try adding the favorite again."
    } else {
        "Waypoint could not save the favorite to its configuration file."
    };
    show(hwnd, NIIF_WARNING, "Favorite not saved", message);
}

fn show(hwnd: HWND, level: NOTIFY_ICON_INFOTIP_FLAGS, title: &str, message: &str) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: super::TRAY_UID,
        uFlags: NIF_INFO,
        dwInfoFlags: level,
        ..Default::default()
    };
    super::write_tip(&mut data.szInfoTitle, title);
    super::write_tip(&mut data.szInfo, message);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}
