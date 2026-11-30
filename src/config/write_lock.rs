use std::io;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{PCWSTR, w};

// 設定画面 (ConfigStore.cs) と保存処理を直列化する。
const MUTEX_NAME: PCWSTR = w!(r"Local\waypoint_config_write");
const WAIT_MS: u32 = 50;

pub(super) struct ConfigWriteLock(HANDLE);

impl ConfigWriteLock {
    pub(super) fn acquire() -> io::Result<Self> {
        Self::acquire_named(MUTEX_NAME, WAIT_MS)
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
