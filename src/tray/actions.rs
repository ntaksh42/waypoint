//! メニュー選択後のアクション実行と、トレイ右クリックメニュー (FR-8.2) 。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow, HMENU, MENUITEMINFOW, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MIIM_BITMAP, SetForegroundWindow, SetMenuItemInfoW, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::quick_launch;
use crate::quick_launch_window;

use super::window::cursor_pos;
use super::{
    ICON_CLOSE, ICON_RELOAD, ID_AUTOSTART, ID_AZURE_REFRESH, ID_EXIT, ID_HELP, ID_OPEN_LOG,
    ID_RELOAD, ID_SETTINGS, WM_DYNAMIC_REFRESHED, refresh_azure_devops, reload, with_state,
};

pub(crate) fn show_quick_launch(hwnd: HWND) {
    let origin = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    let _ = quick_launch_window::show(hwnd, Some(origin));
    // 表示はキャッシュで済ませ、列挙中も入力と描画を止めない。
    // 完了通知で現在の検索語を再評価し、新しいウィンドウも拾う。
    refresh_dynamic(hwnd);
    // Azure DevOps の同期も表示の後。完了通知で候補が変わったときだけ描き直す
    if crate::azure_devops::refresh_due_on_open() {
        refresh_azure_devops(hwnd);
    }
}

/// Quick Launch の `Ctrl+Shift+Enter` で選択した候補を config の
/// ルートメニュー末尾へ追加保存する。同じパスが既にあれば何もしない
/// (`Config::add_item_if_new`)。保存後はトレイメニューと Quick Launch の
/// 検索インデックスを組み直し、その場で見えるようにする。
pub(crate) fn add_entry_to_favorites(hwnd: HWND, entry: quick_launch::Entry) {
    let Some(item) = entry.to_item() else {
        return;
    };
    let saved = with_state(|s| -> std::io::Result<_> {
        let mut state = s.borrow_mut();
        let Some(state) = state.as_mut() else {
            return Ok(None);
        };
        let path = crate::config::config_path()
            .ok_or_else(|| std::io::Error::other("APPDATA is not available"))?;
        let Some(config) = crate::config::save_favorite(&path, item)? else {
            return Ok(None);
        };
        state.config.items = config.items;
        state.config.variables = config.variables;
        Ok(Some(state.dynamic.clone()))
    });
    let dynamic = match saved {
        Ok(Some(dynamic)) => dynamic,
        Ok(None) => return,
        Err(error) => {
            crate::panic_log::record(&format!("failed to save added favorite: {error}"));
            super::notifications::show_favorite_save_failure(hwnd, error.kind());
            return;
        }
    };
    with_state(|s| {
        let state = s.borrow();
        if let Some(state) = state.as_ref() {
            // 増えたのは config の項目 1 件だけ。フル `configure` にすると
            // スタートメニューの再スキャンが道連れになる
            quick_launch_window::configure_config_items(&state.config, &dynamic);
        }
    });
}

/// メニューが閉じた後に列挙し、次回表示用キャッシュを入れ替える。
///
/// Recent フォルダの COM 解決が数十 ms かかる (実測) ため、UI スレッドを
/// 塞がないようバックグラウンドスレッドで行う。結果は `WM_DYNAMIC_REFRESHED`
/// で受け取ってから反映する (`handle_dynamic_refreshed`)。
pub(crate) fn refresh_dynamic(hwnd: HWND) {
    crate::dynamic::refresh_async(hwnd, WM_DYNAMIC_REFRESHED);
}

/// `WM_DYNAMIC_REFRESHED` を受けて、列挙結果を Quick Launch へ反映する。
///
/// `configure_dynamic` (Recent/Frequent Folders と開いている
/// ウィンドウだけを差し替える軽量版) を使う。`configure` (フル `Index::build`)
/// を使うと、ここで毎回 apps/bookmarks/history の再スキャンが道連れになる。
pub(crate) fn handle_dynamic_refreshed() {
    let Some(dynamic) = crate::dynamic::take_refreshed() else {
        return;
    };
    with_state(|s| {
        let mut state = s.borrow_mut();
        let Some(state) = state.as_mut() else {
            return;
        };
        // 表示・終了のたびに届くが、Recent と窓一覧が前回と同じなら索引の
        // 組み直しも一覧の再構築も要らない (`install_index` は差し替え時に
        // `state.dynamic` で組み直すので、索引と常に一致している)
        if state.dynamic == dynamic {
            return;
        }
        quick_launch_window::configure_dynamic(&state.config, &dynamic);
        state.dynamic = dynamic;
    });
    crate::startup_timing::mark("background dynamic snapshot installed on UI thread");
}

static AZURE_STATUS: Mutex<Option<crate::azure_devops::CacheStatus>> = Mutex::new(None);
static AZURE_STATUS_LOADING: AtomicBool = AtomicBool::new(false);

/// Azure DevOps のキャッシュ状態をバックグラウンドで更新する。
/// トレイ右クリック (UI スレッド) で SQLite の `busy_timeout` 待ちを
/// 起こさないため、メニュー構築ではキャッシュ済みの値だけを読む。
pub(crate) fn refresh_azure_status_async() {
    let settings = with_state(|s| {
        s.borrow()
            .as_ref()
            .map(|st| st.config.settings.quick_launch.azure_devops.clone())
    });
    let Some(settings) = settings else {
        return;
    };
    if !settings.enabled {
        *AZURE_STATUS.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(crate::azure_devops::CacheStatus::default());
        return;
    }
    if AZURE_STATUS_LOADING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                AZURE_STATUS_LOADING.store(false, Ordering::Release);
            }
        }
        let _guard = ResetGuard;
        let status = crate::azure_devops::cache_status(&settings);
        *AZURE_STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(status);
    });
}

fn escape_menu_label(label: &str) -> String {
    label.replace('&', "&&")
}

/// トレイの右クリックメニュー (FR-8.2) 。
pub(crate) fn show_tray_menu(hwnd: HWND) {
    let selected = unsafe { track_tray_menu(hwnd) };
    match selected {
        ID_SETTINGS => open_config_in_editor(),
        ID_RELOAD => reload(hwnd),
        ID_AZURE_REFRESH => {
            crate::azure_devops::request_forced_refresh();
            refresh_azure_devops(hwnd);
        }
        ID_HELP => {
            let _ = crate::help::open();
        }
        // GUI サブシステムでは panic の出力先が無く、ログが唯一の手がかり。
        // 場所を覚えなくても開けるようにする
        ID_OPEN_LOG => {
            if let Some(path) = crate::panic_log::log_path() {
                let _ = crate::shell::open_shell_item(&path.to_string_lossy());
            }
        }
        ID_AUTOSTART => {
            let now = crate::autostart::is_enabled();
            let _ = crate::autostart::set_enabled(!now);
        }
        ID_EXIT => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        _ => {}
    }
}

pub(crate) fn open_config_in_editor() {
    open_settings(None);
}

pub(crate) fn open_settings(argument: Option<&str>) {
    if let Ok(exe) = std::env::current_exe() {
        let editor = exe.with_file_name("waypoint-settings.exe");
        let mut command = std::process::Command::new(editor);
        if let Some(argument) = argument {
            command.arg(argument);
        }
        let _ = command.spawn();
    }
}

unsafe fn track_tray_menu(hwnd: HWND) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let built = build_tray_items(menu);
        let pos = cursor_pos();

        let selected = if built.is_ok() {
            let _ = SetForegroundWindow(hwnd);
            TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0,
                pos.x,
                pos.y,
                hwnd,
                None,
            )
            .0 as usize
        } else {
            0
        };

        let _ = DestroyMenu(menu);
        selected
    }
}

/// 起動後に、トレイメニューのアイコンをバックグラウンドで先に読んでおく。
/// 初回の右クリックで同期に読むと 25ms ほど固まる (実測)。
pub fn prefetch_menu_icons() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    crate::icon::prefetch_menu_icons(
        exe.to_string_lossy().as_ref(),
        &[("reload", ICON_RELOAD), ("close", ICON_CLOSE)],
    );
}

unsafe fn build_tray_items(menu: HMENU) -> Result<()> {
    // 先読みの結果を取り込んでから引く (間に合っていなければ従来どおり同期に読む)
    crate::icon::apply_ready();
    unsafe {
        // 異常があれば先頭に出す (FR-7.4)
        let mut warnings: Vec<String> = Vec::new();
        with_state(|s| {
            if let Some(st) = s.borrow().as_ref() {
                if let Some(e) = &st.load_error {
                    warnings.push(e.clone());
                }
                if st.quick_launch_hotkey_failed {
                    warnings.push(format!(
                        "Quick Launch hotkey \"{}\" could not be registered",
                        st.config.settings.quick_launch.hotkey
                    ));
                }
            }
        });
        if let Some(azure) = AZURE_STATUS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            if azure.refresh_in_progress {
                warnings.push("Azure DevOps refresh in progress".to_string());
            } else if azure.failed_projects > 0 {
                warnings.push(format!(
                    "Azure DevOps refresh failed for {} project(s): {}",
                    azure.failed_projects,
                    azure.last_error.unwrap_or_else(|| "see log".to_string())
                ));
            }
        }
        refresh_azure_status_async();
        if !warnings.is_empty() {
            for w in &warnings {
                // AppendMenuW は単独の `&` をアクセスキー指定として消費するため二重化する。
                let label = HSTRING::from(format!("⚠ {}", escape_menu_label(w)));
                AppendMenuW(
                    menu,
                    MF_STRING
                        | windows::Win32::UI::WindowsAndMessaging::MF_DISABLED
                        | windows::Win32::UI::WindowsAndMessaging::MF_GRAYED,
                    0,
                    PCWSTR(label.as_ptr()),
                )?;
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        }

        AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("Settings..."))?;
        if let Some(bitmap) = crate::icon::bitmap_for_settings_sized(16) {
            set_tray_bitmap(menu, ID_SETTINGS, bitmap);
        }
        AppendMenuW(menu, MF_STRING, ID_RELOAD, w!("Reload config"))?;
        set_tray_item_icon(menu, ID_RELOAD, "reload", ICON_RELOAD);
        AppendMenuW(
            menu,
            MF_STRING,
            ID_AZURE_REFRESH,
            w!("Refresh Azure DevOps"),
        )?;

        let autostart_flags = if crate::autostart::is_enabled() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(
            menu,
            autostart_flags,
            ID_AUTOSTART,
            w!("Start with Windows"),
        )?;
        if let Ok(exe) = std::env::current_exe()
            && let Some(bitmap) = crate::icon::bitmap_for_sized(exe.to_string_lossy().as_ref(), 16)
        {
            set_tray_bitmap(menu, ID_AUTOSTART, bitmap);
        }

        AppendMenuW(menu, MF_STRING, ID_OPEN_LOG, w!("Open log"))?;
        AppendMenuW(menu, MF_STRING, ID_HELP, w!("Help"))?;

        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        // バージョンはクリックできる操作ではないので選択不可にする
        let version = HSTRING::from(format!("waypoint {}", env!("CARGO_PKG_VERSION")));
        AppendMenuW(
            menu,
            MF_STRING
                | windows::Win32::UI::WindowsAndMessaging::MF_DISABLED
                | windows::Win32::UI::WindowsAndMessaging::MF_GRAYED,
            0,
            PCWSTR(version.as_ptr()),
        )?;
        AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Exit"))?;
        set_tray_item_icon(menu, ID_EXIT, "close", ICON_CLOSE);
        Ok(())
    }
}

unsafe fn set_tray_item_icon(menu: HMENU, id: usize, key: &str, png: &[u8]) {
    unsafe {
        let Some(bitmap) = crate::icon::bitmap_for_asset_sized(key, png, 16) else {
            return;
        };
        set_tray_bitmap(menu, id, bitmap);
    }
}

unsafe fn set_tray_bitmap(menu: HMENU, id: usize, bitmap: windows::Win32::Graphics::Gdi::HBITMAP) {
    unsafe {
        let info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_BITMAP,
            hbmpItem: bitmap,
            ..Default::default()
        };
        let _ = SetMenuItemInfoW(menu, id as u32, false, &info);
    }
}

#[cfg(test)]
mod tests {
    use super::escape_menu_label;

    #[test]
    fn escape_menu_label_doubles_ampersands() {
        assert_eq!(escape_menu_label("R&D & Ops"), "R&&D && Ops");
        assert_eq!(escape_menu_label("plain"), "plain");
    }
}
