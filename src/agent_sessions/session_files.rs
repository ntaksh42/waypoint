//! セッション記録のファイル一覧を作る。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// `projects/<プロジェクト>/<id>.jsonl` と更新日時。サブエージェントの記録
/// (`<id>/subagents/…`) は再開の対象ではないので 1 階層目だけを見る。
pub(super) fn claude_session_files(projects: &Path) -> Vec<(PathBuf, SystemTime)> {
    read_dir_entries(projects)
        .into_iter()
        .filter(|entry| entry.is_dir)
        .flat_map(|project| read_dir_entries(&project.path))
        .filter(|entry| !entry.is_dir && entry.path.extension().is_some_and(|ext| ext == "jsonl"))
        .filter_map(|entry| Some((entry.path, entry.modified?)))
        .collect()
}

/// `sessions/<年>/<月>/<日>/rollout-*.jsonl` と更新日時。
pub(super) fn codex_rollout_files(sessions: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(sessions) = sessions.canonicalize() else {
        return Vec::new();
    };
    let mut dirs = vec![sessions];
    let mut visited = HashSet::new();
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        for entry in read_dir_entries(&dir) {
            if entry.is_dir {
                // 列挙済みの実体や先祖を指すリンクは、同じディレクトリとして扱う。
                // 通常の子は正規化済みの親から得たパスをそのまま使える。
                if entry.is_symlink {
                    if let Ok(target) = entry.path.canonicalize() {
                        dirs.push(target);
                    }
                } else {
                    dirs.push(entry.path);
                }
            } else if entry.path.extension().is_some_and(|ext| ext == "jsonl")
                && let Some(modified) = entry.modified
            {
                files.push((entry.path, modified));
            }
        }
    }
    files
}

struct DirItem {
    path: PathBuf,
    is_dir: bool,
    is_symlink: bool,
    modified: Option<SystemTime>,
}

/// ディレクトリの中身を、種別と更新日時つきで返す。
///
/// Windows の `DirEntry::metadata` は列挙で得た情報をそのまま返すので、
/// 1 件ずつ `is_dir` / `metadata` で stat し直さずに済む。シンボリックリンクと
/// NTFS ジャンクション (再解析ポイント) だけはリンク自身の情報なので引き直す。
fn read_dir_entries(dir: &Path) -> Vec<DirItem> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let mut meta = entry.metadata().ok()?;
            let is_symlink = meta.file_type().is_symlink()
                || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
            if is_symlink {
                meta = std::fs::metadata(&path).ok()?;
            }
            Some(DirItem {
                is_dir: meta.is_dir(),
                is_symlink,
                modified: meta.modified().ok(),
                path,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_scans_a_session_directory_only_once_when_it_has_an_alias() {
        use std::os::windows::fs::symlink_dir;
        use windows::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-session-dirs-{id:x}"));
        let year = root.join("2026");
        let alias = root.join("linked");
        let cycle = year.join("parent");
        std::fs::create_dir_all(&year).unwrap();
        if let Err(error) = symlink_dir(&year, &alias) {
            std::fs::remove_dir(&year).unwrap();
            std::fs::remove_dir(&root).unwrap();
            assert_eq!(
                error.raw_os_error(),
                Some(ERROR_PRIVILEGE_NOT_HELD.0 as i32)
            );
            return;
        }
        let session =
            year.join("rollout-2026-12-02T17-21-00-019e9275-04bd-7740-bcf4-850037b2ce82.jsonl");
        std::fs::write(&session, []).unwrap();
        symlink_dir(&root, &cycle).unwrap();

        let files = codex_rollout_files(&root);
        std::fs::remove_dir(&cycle).unwrap();
        std::fs::remove_dir(&alias).unwrap();
        std::fs::remove_file(session).unwrap();
        std::fs::remove_dir(year).unwrap();
        std::fs::remove_dir(root).unwrap();

        assert_eq!(files.len(), 1, "{files:?}");
    }

    #[test]
    fn codex_scans_a_session_directory_only_once_when_it_has_a_junction() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-session-junction-{id:x}"));
        let year = root.join("2026");
        let alias = root.join("linked");
        let cycle = year.join("parent");
        std::fs::create_dir_all(&year).unwrap();
        let session =
            year.join("rollout-2026-12-02T17-21-00-019e9275-04bd-7740-bcf4-850037b2ce82.jsonl");
        std::fs::write(&session, []).unwrap();
        let mklink = |link: &Path, target: &Path| {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .status()
                .unwrap()
        };
        assert!(mklink(&alias, &year).success());
        assert!(mklink(&cycle, &root).success());

        let files = codex_rollout_files(&root);
        std::fs::remove_dir(&cycle).unwrap();
        std::fs::remove_dir(&alias).unwrap();
        std::fs::remove_file(session).unwrap();
        std::fs::remove_dir(year).unwrap();
        std::fs::remove_dir(root).unwrap();

        assert_eq!(files.len(), 1, "{files:?}");
    }
}
