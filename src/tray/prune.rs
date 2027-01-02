//! 存在しなくなった登録項目の定期削除 (FR-7.8)。
//!
//! 存在確認は別スレッドで行い、結果を `WM_MISSING_ITEMS_FOUND` で受け取って
//! から UI スレッドで config へ適用する。確認後に設定が変わっていれば、
//! 確認結果は破棄する。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SetTimer, WM_APP};

use super::with_state;
use crate::config::Config;
use crate::quick_launch_window;

pub(crate) const WM_MISSING_ITEMS_FOUND: u32 = WM_APP + 11;
pub(crate) const PRUNE_TIMER_ID: usize = 2;
const PRUNE_INTERVAL_MS: u32 = 10 * 60 * 1000;

static SCANNING: AtomicBool = AtomicBool::new(false);
static RESULT: Mutex<Option<ScanResult>> = Mutex::new(None);

struct ScanningGuard;

impl Drop for ScanningGuard {
    fn drop(&mut self) {
        SCANNING.store(false, Ordering::Release);
    }
}

/// シンボリックリンク / ジャンクションをたどらず、エントリ自体の有無を返す。
/// リンク先が一時的に消えただけの壊れたリンクを自動削除しないため。
/// `NotFound` 以外の I/O エラーはそのまま返し、誤削除を防ぐ。
fn entry_exists(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

struct ScanResult {
    config: Config,
    missing: Vec<String>,
}

/// 起動直後に 1 回走らせ、以後 10 分おきに走らせる。
pub fn start_prune_timer(hwnd: HWND) {
    scan_async(hwnd);
    unsafe {
        let _ = SetTimer(Some(hwnd), PRUNE_TIMER_ID, PRUNE_INTERVAL_MS, None);
    }
}

pub(crate) fn scan_async(hwnd: HWND) {
    let enabled_config = with_state(|s| {
        s.borrow()
            .as_ref()
            .filter(|st| st.config.settings.prune_missing_items)
            .map(|st| st.config.clone())
    });
    let Some(config) = enabled_config else {
        return;
    };
    let paths = config.item_paths();
    if paths.is_empty() || SCANNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let notify = hwnd.0 as isize;
    let scanning = ScanningGuard;
    std::thread::spawn(move || {
        let _scanning = scanning;
        let missing = crate::config::find_missing(&paths, entry_exists);
        let found = !missing.is_empty();
        *RESULT.lock().unwrap_or_else(|e| e.into_inner()) =
            found.then_some(ScanResult { config, missing });
        drop(_scanning);
        if found {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(notify as *mut _)),
                    WM_MISSING_ITEMS_FOUND,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    });
}

/// `WM_MISSING_ITEMS_FOUND` を受けて config から取り除き、保存して
/// Quick Launch の候補を組み直す。
pub(crate) fn apply_missing(hwnd: HWND) {
    let Some(scan) = RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    apply_missing_scan(hwnd, scan, || {
        crate::config::config_path()
            .ok_or_else(|| std::io::Error::other("APPDATA is not available"))
    });
}

fn apply_missing_scan(
    hwnd: HWND,
    scan: ScanResult,
    config_path: impl FnOnce() -> std::io::Result<PathBuf>,
) {
    let message = with_state(|s| {
        let mut state = s.borrow_mut();
        let state = state.as_mut()?;
        if state.config != scan.config {
            return None;
        }
        let saved = config_path()
            .and_then(|path| crate::config::save_pruned_config(&path, &scan.config, &scan.missing));
        let pruned = match saved {
            Ok(pruned) => pruned?,
            Err(e) => {
                crate::panic_log::record(&format!(
                    "failed to save after removing missing items: {e}"
                ));
                return None;
            }
        };
        state.config = pruned.config;
        for (name, path) in &pruned.removed {
            crate::panic_log::record(&format!("removed missing item \"{name}\": {path}"));
        }
        quick_launch_window::configure_config_items(&state.config, &state.dynamic);
        crate::config::pruned_message(&pruned.removed)
    });
    if let Some(message) = message {
        super::notifications::show_pruned_items(hwnd, &message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_result_does_not_prune_an_item_updated_during_the_scan() {
        let temp = std::env::temp_dir().join(format!(
            "waypoint-prune-result-{:x}",
            windows::core::GUID::new().unwrap().to_u128()
        ));
        std::fs::create_dir_all(&temp).unwrap();
        let path = temp.join("config.json");
        let original = r#"{"items":[{"type":"folder","name":"Old","path":"C:\\restored"}]}"#;
        let changed = r#"{"items":[{"type":"folder","name":"Re-added","path":"C:\\restored"}]}"#;
        std::fs::write(&path, changed).unwrap();
        with_state(|s| {
            *s.borrow_mut() = Some(crate::tray::AppState {
                config: serde_json::from_str::<Config>(changed).unwrap(),
                dynamic: Default::default(),
                load_error: None,
                quick_launch_hotkey_failed: false,
            });
        });
        let scan = ScanResult {
            config: serde_json::from_str(original).unwrap(),
            missing: vec![r"C:\restored".to_string()],
        };

        apply_missing_scan(HWND::default(), scan, || Ok(path.clone()));

        let on_disk = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(temp).unwrap();
        assert_eq!(on_disk, changed);
    }

    #[test]
    fn scanning_guard_resets_flag_on_panic() {
        SCANNING.store(true, Ordering::Release);
        let _ = std::panic::catch_unwind(|| {
            let _guard = ScanningGuard;
            panic!("simulated panic in find_missing");
        });
        assert!(!SCANNING.load(Ordering::Acquire));
    }

    #[test]
    fn broken_symlink_is_preserved_as_existing() {
        use std::os::windows::fs::symlink_file;
        use windows::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

        let root = std::env::temp_dir().join(format!(
            "waypoint-prune-symlink-{:x}",
            windows::core::GUID::new().unwrap().to_u128()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("missing-target.txt");
        let link = root.join("dangling.lnk");
        if let Err(error) = symlink_file(&target, &link) {
            std::fs::remove_dir_all(&root).unwrap();
            assert_eq!(
                error.raw_os_error(),
                Some(ERROR_PRIVILEGE_NOT_HELD.0 as i32)
            );
            return;
        }
        assert!(matches!(entry_exists(&link), Ok(true)));
        assert!(matches!(entry_exists(&target), Ok(false)));
        let missing = crate::config::find_missing(
            &[
                link.to_string_lossy().into_owned(),
                target.to_string_lossy().into_owned(),
            ],
            entry_exists,
        );
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(missing, vec![target.to_string_lossy().into_owned()]);
    }
}
