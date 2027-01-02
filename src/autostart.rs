//! Windows 起動時の自動実行 (FR-8.4) 。
//!
//! HKCU の Run キーに実行ファイルのパスを書く。管理者権限は不要。

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR, w};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE_NAME: PCWSTR = w!("waypoint");

/// `HKEY` をスコープ終了時に確実に閉じる RAII ガード。
struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_run_key(access: REG_SAM_FLAGS) -> Option<RegKeyGuard> {
    let mut key = HKEY::default();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, access, &mut key) };
    rc.is_ok().then_some(RegKeyGuard(key))
}

fn create_run_key(access: REG_SAM_FLAGS) -> std::io::Result<RegKeyGuard> {
    let mut key = HKEY::default();
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            access,
            None,
            &mut key,
            None,
        )
    };
    rc.ok()
        .map(|()| RegKeyGuard(key))
        .map_err(std::io::Error::other)
}

/// 自動起動が有効か。
pub fn is_enabled() -> bool {
    let Some(key) = open_run_key(KEY_READ) else {
        return false;
    };
    let mut size = 0u32;
    let rc = unsafe { RegQueryValueExW(key.0, VALUE_NAME, None, None, None, Some(&mut size)) };
    rc.is_ok()
}

/// 自動起動を設定する。
pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    let key = create_run_key(KEY_WRITE)?;

    let result = if enabled {
        let exe = std::env::current_exe()?;
        // パスに空白が含まれても解釈されるよう引用符で囲む
        let quoted = HSTRING::from(format!("\"{}\"", exe.display()));
        let bytes = unsafe {
            std::slice::from_raw_parts(
                quoted.as_ptr() as *const u8,
                // 終端 NUL を含めた長さ
                (quoted.len() + 1) * 2,
            )
        };
        unsafe { RegSetValueExW(key.0, VALUE_NAME, None, REG_SZ, Some(bytes)) }
    } else {
        let rc = unsafe { RegDeleteValueW(key.0, VALUE_NAME) };
        // 元から無い場合も成功扱いにする
        if rc == ERROR_FILE_NOT_FOUND {
            windows::Win32::Foundation::WIN32_ERROR(0)
        } else {
            rc
        }
    };

    result.ok().map_err(std::io::Error::other)
}

/// `REG_SZ` 値を読む。キーや値が無い・型が違う場合は `None`。
pub(crate) fn read_reg_sz(key: HKEY, value_name: PCWSTR) -> Option<String> {
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            value_name,
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    if rc.is_err() || value_type != REG_SZ || size == 0 {
        return None;
    }
    let words = (size as usize).div_ceil(2);
    let mut buf = vec![0u16; words];
    let mut buf_bytes = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            value_name,
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr().cast::<u8>()),
            Some(&mut buf_bytes),
        )
    };
    if rc.is_err() || value_type != REG_SZ {
        return None;
    }
    let valid_words = (buf_bytes as usize) / 2;
    let slice = &buf[..valid_words.min(buf.len())];
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    Some(String::from_utf16_lossy(&slice[..end]))
}

/// 現在の実行ファイル自身が登録した自動起動エントリだけを削除する。
/// 別ディレクトリに置かれた別の `waypoint.exe` の登録は残す。
pub fn remove_if_owned() -> std::io::Result<()> {
    let expected_exe = std::env::current_exe()?;
    let Some(key) = open_run_key(KEY_READ | KEY_WRITE) else {
        return Ok(());
    };
    let Some(value) = read_reg_sz(key.0, VALUE_NAME) else {
        return Ok(());
    };
    if !run_value_matches_exe(&value, &expected_exe) {
        return Ok(());
    }
    let rc = unsafe { RegDeleteValueW(key.0, VALUE_NAME) };
    if rc == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        rc.ok().map_err(std::io::Error::other)
    }
}

fn extract_command_exe(value: &str) -> &str {
    let trimmed = value.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split_once('"').map_or(rest, |(path, _)| path)
    } else {
        trimmed
    }
}

fn run_value_matches_exe(value: &str, expected_exe: &std::path::Path) -> bool {
    let expected = expected_exe.to_string_lossy().to_lowercase();
    let trimmed = value.trim();
    if trimmed.starts_with('"') {
        return extract_command_exe(trimmed).to_lowercase() == expected;
    }
    let candidate = trimmed.to_lowercase();
    candidate == expected
        || candidate
            .strip_prefix(&expected)
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn run_value_matching_handles_quotes_arguments_and_case() {
        let exe = Path::new(r"C:\Users\Me\AppData\Local\Programs\waypoint\waypoint.exe");
        assert!(run_value_matches_exe(
            r#""C:\Users\Me\AppData\Local\Programs\waypoint\waypoint.exe""#,
            exe
        ));
        assert!(run_value_matches_exe(
            r#""c:\users\me\appdata\local\programs\waypoint\waypoint.exe" --minimized"#,
            exe
        ));
        assert!(run_value_matches_exe(
            r"C:\Users\me\AppData\Local\Programs\waypoint\WAYPOINT.EXE",
            exe
        ));
        assert!(!run_value_matches_exe(
            r#""D:\other\waypoint\waypoint.exe""#,
            exe
        ));
        assert!(!run_value_matches_exe("", exe));
    }
}
