//! タスクトレイ常駐と、アプリ全体のメッセージ処理。
//!
//! ウィンドウは見せないが、`HWND_MESSAGE` の子ではなく
//! 「非表示の通常ウィンドウ」にしている。理由は 2 つ:
//!
//! - Quick Launch の所有ウィンドウとして使う。
//! - 二重起動時に `FindWindowW` で先行プロセスを探す (FR-8.3) 。
//!   メッセージ専用ウィンドウは列挙・検索の対象外になる。

mod actions;
mod index_build;
mod notifications;
mod prune;
mod window;

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, FindWindowW, IDI_APPLICATION, LoadIconW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetTimer, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, Result, w};

use crate::config::{Config, LoadOutcome};
use crate::quick_launch_window;
use crate::trigger::{self, Registration};

pub use actions::prefetch_menu_icons;
pub(crate) use index_build::WM_INDEX_BUILT;
pub use prune::start_prune_timer;
use window::wnd_proc;

static TASKBAR_CREATED_MSG: OnceLock<u32> = OnceLock::new();

/// Explorer 再起動時に飛ぶ `TaskbarCreated` の登録済みメッセージ番号。
pub(crate) fn taskbar_created_msg() -> u32 {
    *TASKBAR_CREATED_MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// トレイアイコンからの通知。WM_APP 以降はアプリが自由に使える。
pub(crate) const WM_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
/// 二重起動時に既存プロセスへ Quick Launch の表示を要求する。
pub const WM_OPEN_QUICK_LAUNCH: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
pub(crate) const WM_RELOAD_CONFIG: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;
pub const WM_AZURE_DEVOPS_REFRESHED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 8;
/// `dynamic::refresh_async` の完了通知 (Recent/Frequent/Windows の再列挙)。
pub const WM_DYNAMIC_REFRESHED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 10;
pub(crate) const WM_AZURE_OPTIMIZED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 13;
const TRAY_UID: u32 = 1;

/// Azure DevOps のフル同期タイマー (`SetTimer` の `nIDEvent`)。差分同期は
/// 削除・対象外化を検知できないため、これで定期的に取りこぼしを補正する。
pub(crate) const AZURE_FULL_REFRESH_TIMER_ID: usize = 1;
const AZURE_FULL_REFRESH_INTERVAL_MS: u32 = 12 * 60 * 60 * 1000;

// トレイの右クリックメニューの項目 ID
pub(crate) const ID_SETTINGS: usize = 9001;
pub(crate) const ID_RELOAD: usize = 9002;
pub(crate) const ID_AUTOSTART: usize = 9003;
pub(crate) const ID_EXIT: usize = 9004;
pub(crate) const ID_AZURE_REFRESH: usize = 9005;
pub(crate) const ID_OPEN_LOG: usize = 9006;
pub(crate) const ID_HELP: usize = 9007;
pub(crate) const ICON_RELOAD: &[u8] = include_bytes!("../../assets/menu/reload.png");
pub(crate) const ICON_CLOSE: &[u8] = include_bytes!("../../assets/menu/close.png");

pub const CLASS_NAME: PCWSTR = w!("WaypointMessageWindow");

thread_local! {
    /// 現在の設定と Quick Launch の動的候補。
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub(crate) struct AppState {
    pub(crate) config: Config,
    pub(crate) dynamic: crate::dynamic::Menus,
    /// 設定の読み込みに失敗した理由。空メニューで起動した場合に入る。
    pub(crate) load_error: Option<String>,
    pub(crate) quick_launch_hotkey_failed: bool,
}

/// `STATE` へアクセスするヘルパー。モジュール分割後も他ファイルから
/// thread_local の中身を読み書きできるようにする。
pub(crate) fn with_state<R>(f: impl FnOnce(&RefCell<Option<AppState>>) -> R) -> R {
    STATE.with(f)
}

/// 設定を読み込み、Quick Launch の候補の構築を始める。
///
/// 重い部分 (検索インデックスと Recent/Frequent の列挙) はバックグラウンドで
/// 行い、ここでは config 由来の候補だけを即座に反映して戻る
/// (`index_build` 参照)。Azure DevOps の同期は索引の差し替え後に始まる。
pub fn load_state(hwnd: HWND) {
    let config_started = crate::startup_timing::enabled().then(Instant::now);
    let (config, load_error) = load_config();
    if let Some(started) = config_started {
        crate::startup_timing::mark_elapsed("config loaded", started.elapsed());
    }
    let dynamic = with_state(|s| {
        s.borrow()
            .as_ref()
            .map(|st| st.dynamic.clone())
            .unwrap_or_default()
    });
    // 取得範囲が変わり得るので、索引構築の後に始まる同期では取り直す。
    // 起動時は比べる設定が無いので通常の同期になる
    let azure_changed = with_state(|s| {
        s.borrow().as_ref().is_some_and(|st| {
            st.config.settings.quick_launch.azure_devops
                != config.settings.quick_launch.azure_devops
        })
    });
    if azure_changed {
        crate::azure_devops::request_forced_refresh();
    }
    quick_launch_window::configure_settings(&config, &dynamic);
    index_build::build_async(hwnd, config.clone());
    crate::dynamic::refresh_async(hwnd, WM_DYNAMIC_REFRESHED);
    store_state(config, dynamic, load_error);
    actions::refresh_azure_status_async();
    crate::startup_timing::mark("background index and dynamic refresh started");
}

/// `load_state` の同期版。結果を書き出してすぐ終了する `--selftest` 用。
pub fn load_state_blocking() {
    let (config, load_error) = load_config();
    let dynamic = crate::dynamic::refresh();
    quick_launch_window::configure(&config, &dynamic);
    store_state(config, dynamic, load_error);
}

fn load_config() -> (Config, Option<String>) {
    let (config, load_error) = match crate::config::load() {
        LoadOutcome::Loaded(c) => {
            crate::panic_log::record(&format!("config loaded: {} items", c.items.len()));
            (c, None)
        }
        LoadOutcome::Created(c) => {
            crate::panic_log::record("config not found; wrote defaults");
            (c, None)
        }
        // 壊れた設定でも起動は続ける (FR-7.4)
        LoadOutcome::Failed(e) => {
            crate::panic_log::record(&format!("config load failed: {e}"));
            (Config::default(), Some(e))
        }
    };
    // 解決できない変数を含む項目をログへ残す (FR-5.4)。
    for (name, path) in crate::config::unresolved_items(&config) {
        crate::panic_log::record(&format!("unresolved variable in \"{name}\": {path}"));
    }
    (config, load_error)
}

fn store_state(config: Config, dynamic: crate::dynamic::Menus, load_error: Option<String>) {
    STATE.with(|s| {
        *s.borrow_mut() = Some(AppState {
            config,
            dynamic,
            load_error,
            quick_launch_hotkey_failed: false,
        })
    });
}

/// 設定を読み直して Quick Launch の候補を組み立て直す (FR-8.2) 。
pub fn reload(hwnd: HWND) {
    // ホットキーが変わっているかもしれないので張り直す
    trigger::unregister_hotkeys(hwnd);
    // 項目のパスやアイコン指定が変わっている可能性がある。
    // 古いビットマップを使い回さないよう捨ててから組み直す
    crate::icon::clear_cache();
    load_state(hwnd);
    let quick_reg = register_quick_launch_hotkey_from_config(hwnd);
    set_quick_launch_hotkey_failed(!quick_reg.is_active());
}

/// Azure DevOps のキャッシュ同期を開始する。完了後の通知で Quick Launch の
/// 検索インデックスだけを差し替えるため、メニュー表示経路へは入らない。
pub fn refresh_azure_devops(hwnd: HWND) {
    STATE.with(|state| {
        let state = state.borrow();
        let Some(state) = state.as_ref() else {
            return;
        };
        let _ = crate::azure_devops::refresh_async(
            state.config.settings.quick_launch.azure_devops.clone(),
            hwnd,
            WM_AZURE_DEVOPS_REFRESHED,
        );
    });
}

pub fn register_quick_launch_hotkey_from_config(hwnd: HWND) -> Registration {
    STATE.with(|s| match s.borrow().as_ref() {
        Some(state) => {
            trigger::register_quick_launch_hotkey(hwnd, &state.config.settings.quick_launch.hotkey)
        }
        None => Registration::Failed,
    })
}

/// 現在の Quick Launch ホットキー設定。診断表示に使う。
pub fn quick_launch_hotkey_spec() -> String {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|st| st.config.settings.quick_launch.hotkey.clone())
            .unwrap_or_default()
    })
}

/// 読み込み済みの設定の項目数。診断表示に使う。
pub fn item_count() -> usize {
    STATE.with(|s| s.borrow().as_ref().map_or(0, |st| st.config.items.len()))
}

pub fn set_quick_launch_hotkey_failed(failed: bool) {
    STATE.with(|s| {
        if let Some(state) = s.borrow_mut().as_mut() {
            state.quick_launch_hotkey_failed = failed;
        }
    });
}

/// 受け口ウィンドウだけを作る。トレイアイコンはまだ出さない。
///
/// ホットキー登録には既にこのウィンドウが要る。アイコンが見えてから
/// ホットキーが使えるまでの間にユーザーが触れる隙を作らないよう、
/// 先にウィンドウだけ作って呼び出し側で設定読込・ホットキー登録を
/// 済ませ、その後で `show_icon` を呼ぶ運用にする (main.rs 参照)。
pub fn create_window() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let icon_resource = PCWSTR(std::ptr::without_provenance(1));
        let app_icon = LoadIconW(Some(instance.into()), icon_resource)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))?;

        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            hIcon: app_icon,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        // WS_EX_TOOLWINDOW: Alt+Tab とタスクバーに出さない。
        // WS_VISIBLE を立てないので画面にも現れない。
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("waypoint"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = taskbar_created_msg();

        Ok(hwnd)
    }
}

/// Azure DevOps の PR 履歴 (Completed/Abandoned) 同期を 12 時間おきに
/// 走らせるタイマーを開始する。Active PR / Work Item は DevDeck 側の
/// バックグラウンド同期に任せるので、waypoint 側で定期実行するのはこの
/// 履歴分だけになる。
pub fn start_azure_full_refresh_timer(hwnd: HWND) {
    unsafe {
        let _ = SetTimer(
            Some(hwnd),
            AZURE_FULL_REFRESH_TIMER_ID,
            AZURE_FULL_REFRESH_INTERVAL_MS,
            None,
        );
    }
}

/// トレイアイコンを表示する。`create_window` で作ったハンドルを渡す。
pub fn show_icon(hwnd: HWND) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let icon_resource = PCWSTR(std::ptr::without_provenance(1));
        let app_icon = LoadIconW(Some(instance.into()), icon_resource)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))?;

        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: app_icon,
            ..Default::default()
        };
        write_tip(&mut data.szTip, "waypoint");

        Shell_NotifyIconW(NIM_ADD, &data).ok()?;

        Ok(())
    }
}

/// トレイアイコンを取り除く。終了時に呼ばないとアイコンが残る。
pub fn remove(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

/// szTip は固定長の UTF-16 配列。末尾の NUL を残して切り詰める。
fn write_tip(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let src: Vec<u16> = text.encode_utf16().collect();
    let mut len = src.len().min(dst.len() - 1);
    // 切り詰め位置が上位サロゲートに当たると半端なペアになるため 1 単位戻す。
    if len > 0 && (0xD800..=0xDBFF).contains(&src[len - 1]) {
        len -= 1;
    }
    dst[..len].copy_from_slice(&src[..len]);
    dst[len] = 0;
}

/// 管理画面から常駐部へ設定の再読み込みを通知する。
pub fn signal_reload() -> bool {
    unsafe {
        let Ok(hwnd) = FindWindowW(CLASS_NAME, None) else {
            return false;
        };
        PostMessageW(
            Some(hwnd),
            WM_RELOAD_CONFIG,
            Default::default(),
            Default::default(),
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::write_tip;

    #[test]
    fn write_tip_drops_split_leading_surrogate() {
        // '😀' は UTF-16 で 2 単位 (上位 + 下位)。NUL 分を除いた枠が 3 単位なら
        // "ab" (2 単位) + 上位サロゲート (1 単位) になるので 2 単位へ切り詰める。
        let mut buf = [0u16; 4];
        write_tip(&mut buf, "ab😀");
        assert_eq!(buf, [b'a' as u16, b'b' as u16, 0, 0]);
    }

    #[test]
    fn write_tip_keeps_complete_surrogate_pair() {
        let mut buf = [0u16; 5];
        write_tip(&mut buf, "ab😀");
        let expected: Vec<u16> = "ab😀".encode_utf16().chain(Some(0)).collect();
        assert_eq!(buf.as_slice(), expected.as_slice());
    }
}
