use std::io;
use std::path::Path;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::PCWSTR;

// 設定画面 (ConfigStore.cs) と保存処理を直列化する。
#[cfg(not(test))]
const MUTEX_NAME: PCWSTR = windows::core::w!(r"Local\waypoint_config_write");
const WAIT_MS: u32 = 2000;

pub(super) struct ConfigWriteLock(HANDLE);

impl ConfigWriteLock {
    #[cfg(not(test))]
    pub(super) fn acquire(_path: &Path) -> io::Result<Self> {
        Self::acquire_named(MUTEX_NAME, WAIT_MS)
    }

    #[cfg(test)]
    pub(super) fn acquire(path: &Path) -> io::Result<Self> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        use windows::core::HSTRING;

        // 異なる一時設定ファイルを使う並列テスト同士で待ち合わせない。
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        let name = HSTRING::from(format!(r"Local\waypoint_config_test_{:x}", hasher.finish()));
        Self::acquire_named(PCWSTR(name.as_ptr()), WAIT_MS)
    }

    fn acquire_named(name: PCWSTR, timeout: u32) -> io::Result<Self> {
        let handle = unsafe { CreateMutexW(None, false, name) }.map_err(io::Error::other)?;
        match unsafe { WaitForSingleObject(handle, timeout) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            wait => {
                let error = if wait == WAIT_TIMEOUT {
                    io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Waypoint configuration is being saved",
                    )
                } else {
                    io::Error::other(windows::core::Error::from_thread())
                };
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(error)
            }
        }
    }
}

impl Drop for ConfigWriteLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{GUID, HSTRING};

    #[test]
    fn separate_fixture_files_do_not_share_the_application_write_lock() {
        let name = format!("waypoint-config-{:x}", GUID::new().unwrap().to_u128());
        let root = std::env::temp_dir().join(name);
        let first = root.join("first").join("config.json");
        let second = root.join("second").join("config.json");
        let _first = ConfigWriteLock::acquire(&first).unwrap();
        let result = std::thread::spawn(move || ConfigWriteLock::acquire(&second).is_ok())
            .join()
            .unwrap();

        assert!(result);
    }

    #[test]
    fn another_writer_must_wait_until_the_lock_is_released() {
        let name = HSTRING::from(format!(
            r"Local\waypoint_config_write_{:x}",
            GUID::new().unwrap().to_u128()
        ));
        let lock = ConfigWriteLock::acquire_named(PCWSTR(name.as_ptr()), 0).unwrap();
        let check = || {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        ConfigWriteLock::acquire_named(PCWSTR(name.as_ptr()), 0)
                            .err()
                            .map(|e| e.kind())
                    })
                    .join()
                    .unwrap()
            })
        };
        assert_eq!(check(), Some(io::ErrorKind::TimedOut));
        drop(lock);
        assert_eq!(check(), None);
    }
}
