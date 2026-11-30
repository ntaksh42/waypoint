//! ウィンドウを所有する実行ファイル名を調べる。プロセスの列挙と終了 (`k ` プレフィックス、FR-9.15.2)。

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, HWND};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use windows::core::{HRESULT, PWSTR};

/// `k ` プレフィックスの候補 1 件分。
pub struct ProcessEntry {
    pub identity: ProcessIdentity,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub(crate) pid: u32,
    pub(crate) created: u64,
}

/// 実行中プロセスのスナップショットを取る (FR-9.15.2)。
///
/// Quick Launch は `k ` に入ったときに取得し、同じウィンドウ内では使い回す。
/// 自分自身 (`waypoint.exe` / `waypoint-settings.exe`) は自己終了事故を
/// 防ぐため常に除外する。終了するとログオン中の操作を続けられなくなる
/// プロセス (`is_protected`) も除外する。
pub fn list_processes() -> Vec<ProcessEntry> {
    let own_pid = std::process::id();
    let mut result = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return result;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0 && pid != own_pid {
                    let name = wchar_to_string(&entry.szExeFile);
                    if !name.is_empty()
                        && !is_own_executable(&name)
                        && !is_protected(pid, &name)
                        && let Some(process) = read_process(pid, name)
                    {
                        result.push(process);
                    }
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    result
}

/// 自分自身の別プロセス (設定画面 `waypoint-settings.exe` 等) も候補から除く。
fn is_own_executable(name: &str) -> bool {
    name.eq_ignore_ascii_case("waypoint.exe") || name.eq_ignore_ascii_case("waypoint-settings.exe")
}

/// Windows の `System` プロセスの PID。
const SYSTEM_PID: u32 = 4;
/// 確認なしの終了 (FR-9.15.2) の対象にしないプロセス。
const PROTECTED_PROCESSES: [&str; 11] = [
    "explorer.exe",
    "dwm.exe",
    "csrss.exe",
    "winlogon.exe",
    "wininit.exe",
    "lsass.exe",
    "services.exe",
    "smss.exe",
    "svchost.exe",
    "sihost.exe",
    "ctfmon.exe",
];

fn is_protected(pid: u32, name: &str) -> bool {
    pid == SYSTEM_PID
        || PROTECTED_PROCESSES
            .iter()
            .any(|protected| name.eq_ignore_ascii_case(protected))
}

fn wchar_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 一覧取得時と同じプロセスがまだ存在する場合だけ終了する。
///
/// 管理者権限プロセス等 UIPI で `OpenProcess` / `TerminateProcess` が
/// 失敗しうるが、呼び出し側 (Quick Launch) は結果を問わず一覧を閉じる
/// だけで、失敗を例外化しない (FR-9.4 のネットワークパス確認と同じ扱い)。
pub fn kill(process: ProcessIdentity) {
    unsafe {
        let Ok(handle) = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            process.pid,
        ) else {
            return;
        };
        // PID は再利用されるので、照合と終了は同じハンドルに対して行う。
        if creation_time(handle) == Some(process.created) {
            let _ = TerminateProcess(handle, 1);
        }
        let _ = CloseHandle(handle);
    }
}

fn creation_time(handle: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

fn read_process(pid: u32, name: String) -> Option<ProcessEntry> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let created = creation_time(handle);
    let path = image_path(handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    let path = path?;
    if !path.rsplit(['\\', '/']).next()?.eq_ignore_ascii_case(&name) {
        return None;
    }
    Some(ProcessEntry {
        identity: ProcessIdentity {
            pid,
            created: created?,
        },
        name,
        path,
    })
}

/// 指定ウィンドウを所有するプロセスの実行ファイル名。
pub fn process_name_of(hwnd: HWND) -> Option<String> {
    let full = process_path_of(hwnd)?;
    // フルパスから実行ファイル名だけ取り出す
    Some(full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string())
}

/// 指定ウィンドウを所有するプロセスの実行ファイルのフルパス。
pub fn process_path_of(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    process_path_of_pid(pid)
}

/// 指定 PID のプロセスの実行ファイルのフルパス。
pub fn process_path_of_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }

    unsafe {
        // 名前を読むだけなので最小の権限で開く。
        // これなら昇格プロセスでも成功することがある。
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;

        let path = image_path(handle);
        let _ = CloseHandle(handle);
        path
    }
}

fn image_path(handle: HANDLE) -> Option<String> {
    fn query(handle: HANDLE, buffer: &mut [u16]) -> windows::core::Result<String> {
        let mut len = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        }?;
        Ok(String::from_utf16_lossy(&buffer[..len as usize]))
    }
    match query(handle, &mut [0u16; 260]) {
        Err(error) if error.code() == HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0) => {
            query(handle, &mut vec![0; 32_768]).ok()
        }
        result => result.ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_processes_excludes_the_calling_process_itself() {
        let processes = list_processes();
        let own_pid = std::process::id();
        assert!(
            !processes
                .iter()
                .any(|process| process.identity.pid == own_pid)
        );
    }

    #[test]
    fn list_processes_excludes_waypoint_executables_by_name() {
        let processes = list_processes();
        assert!(
            !processes
                .iter()
                .any(|process| is_own_executable(&process.name))
        );
    }

    #[test]
    fn is_own_executable_is_case_insensitive() {
        assert!(is_own_executable("waypoint.exe"));
        assert!(is_own_executable("WAYPOINT.EXE"));
        assert!(is_own_executable("waypoint-settings.exe"));
        assert!(!is_own_executable("notepad.exe"));
    }

    #[test]
    fn protected_processes_are_never_listed() {
        assert!(is_protected(1234, "EXPLORER.EXE"));
        assert!(is_protected(SYSTEM_PID, "System"));
        assert!(!is_protected(1234, "notepad.exe"));
        assert!(
            !list_processes()
                .iter()
                .any(|process| is_protected(process.identity.pid, &process.name))
        );
    }

    #[test]
    fn kill_on_a_nonexistent_pid_does_not_panic() {
        kill(ProcessIdentity {
            pid: u32::MAX,
            created: 0,
        });
    }

    #[test]
    fn stale_process_identity_leaves_the_current_process_at_that_pid_running() {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};

        let mut child = std::process::Command::new("ping.exe")
            .args(["-t", "127.0.0.1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();
        let handle = HANDLE(child.as_raw_handle());
        let created = creation_time(handle).unwrap();
        kill(ProcessIdentity {
            pid: child.id(),
            created: created - 1,
        });
        let stale_outcome = unsafe { WaitForSingleObject(handle, 200) };
        kill(ProcessIdentity {
            pid: child.id(),
            created,
        });
        let current_outcome = unsafe { WaitForSingleObject(handle, 1000) };
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(stale_outcome, WAIT_TIMEOUT);
        assert_eq!(current_outcome, WAIT_OBJECT_0);
    }
}
