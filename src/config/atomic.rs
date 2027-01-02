//! ファイルを途中状態にしないための書き込み・置換ヘルパー。

use std::io::{self, Write};
use std::path::Path;

/// `contents` を `path` へ書き出し、`sync_all` でディスクまで確定させる。
/// 書き込みや同期に失敗したら作りかけのファイルを削除してエラーを返す。
pub(super) fn write_synced(path: &Path, contents: &str) -> io::Result<()> {
    write_bytes_synced(path, contents.as_bytes())
}

/// バイト列をそのまま `path` へ書き出し、`sync_all` で確定させる。
pub(super) fn write_bytes_synced(path: &Path, contents: &[u8]) -> io::Result<()> {
    let result = (|| {
        let mut file = std::fs::File::create(path)?;
        file.write_all(contents)?;
        file.sync_all()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// `shared.json` などの退避先 (`bak.json`) を更新せずにバイト列を原子的に復元する。
pub(super) fn restore_atomic_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    write_bytes_synced(&tmp, contents)?;
    if let Err(e) = replace_atomic(&tmp, path, None) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// 作成済みの `src` で `dst` を原子的に置き換える。
/// `dst` の存在確認は `symlink_metadata` を使い、`NotFound` 以外のエラーはそのまま返す。
/// `backup` を指定し、`dst` が既にある場合は `ReplaceFileW` で退避先へ移す。
pub(super) fn replace_atomic(src: &Path, dst: &Path, backup: Option<&Path>) -> io::Result<()> {
    let exists = match std::fs::symlink_metadata(dst) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if exists {
        // ReplaceFileW なら既存ファイルを残したまま原子的に差し替えられる。
        // std::fs::rename(tmp, path) は Windows では既存 path を上書きできない
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{REPLACEFILE_WRITE_THROUGH, ReplaceFileW};
        use windows::core::PCWSTR;

        let dst_wide: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
        let src_wide: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
        let bak_wide: Option<Vec<u16>> =
            backup.map(|bak| bak.as_os_str().encode_wide().chain(Some(0)).collect());
        let bak_ptr = bak_wide
            .as_deref()
            .map_or(PCWSTR::null(), |wide| PCWSTR(wide.as_ptr()));
        unsafe {
            ReplaceFileW(
                PCWSTR(dst_wide.as_ptr()),
                PCWSTR(src_wide.as_ptr()),
                bak_ptr,
                REPLACEFILE_WRITE_THROUGH,
                None,
                None,
            )
            .map_err(io::Error::other)
        }
    } else {
        std::fs::rename(src, dst)
    }
}

/// クラッシュや電源断でファイルが途中状態にならないよう、
/// temp に書いて同期してから置換する。書き込み中の中断では既存ファイルが無傷で残る。
pub(crate) fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    write_synced(&tmp, contents)?;
    let bak = path.with_extension("bak.json");
    if let Err(e) = replace_atomic(&tmp, path, Some(&bak)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}
