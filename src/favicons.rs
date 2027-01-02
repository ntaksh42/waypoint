//! Chrome / Edge の `Favicons` DB から、ブックマーク URL に対応する
//! favicon の画像データ (PNG) を読む。
//!
//! `Bookmarks` (JSON) と同じプロファイルディレクトリに SQLite の
//! `Favicons` が置かれている。ブラウザ起動中は排他ロックされている
//! ことがあるため、読み取り専用・immutable モードで開き、失敗しても
//! 致命的ではないので None を返す。

use std::path::{Path, PathBuf};

use rusqlite::Connection;

/// ブックマーク URL に対応する favicon の PNG バイト列を得る。
///
/// `page_url` は完全一致 (Chrome はブックマークした時点の URL をそのまま
/// キーにする)。見つからなければ None。
pub fn lookup(url: &str) -> Option<Vec<u8>> {
    profile_paths()
        .into_iter()
        .find_map(|path| query(&path, url))
}

fn sqlite_uri(db_path: &Path) -> String {
    // SQLite は URI 中のバックスラッシュを解釈しないのでスラッシュへ変換する。
    let path = db_path.to_string_lossy().replace('\\', "/");
    let path = crate::browser_history::encode_uri_path(&path);
    // UNC パス (`\\server\share\...`) は `file://server/share/...` 形式にする。
    if let Some(unc) = path.strip_prefix("//") {
        format!("file://{unc}?immutable=1")
    } else {
        format!("file:/{path}?immutable=1")
    }
}

fn query(db_path: &Path, url: &str) -> Option<Vec<u8>> {
    // 実ファイルを直接開くとブラウザのロックと競合するため immutable で開く。
    let uri = sqlite_uri(db_path);
    let conn = Connection::open_with_flags(
        uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;

    conn.query_row(
        "SELECT fb.image_data
         FROM icon_mapping im
         JOIN favicon_bitmaps fb ON fb.icon_id = im.icon_id
         WHERE im.page_url = ?1
           AND fb.image_data IS NOT NULL
           AND length(fb.image_data) > 0
         ORDER BY fb.width DESC
         LIMIT 1",
        [url],
        |row| row.get::<_, Vec<u8>>(0),
    )
    .ok()
}

fn profile_paths() -> Vec<PathBuf> {
    let Some(local) = dirs::data_local_dir() else {
        return Vec::new();
    };
    [
        local.join("Google\\Chrome\\User Data\\Default\\Favicons"),
        local.join("Microsoft\\Edge\\User Data\\Default\\Favicons"),
    ]
    .into_iter()
    .filter(|path| path.exists())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_favicons_from_profile_paths_with_sqlite_uri_characters() {
        const URL: &str = "https://example.com/";
        let id = windows::core::GUID::new().unwrap().to_u128();
        for suffix in ["plain", "with#hash", "with%20percent"] {
            let path = std::env::temp_dir().join(format!("waypoint-favicons-{id:x}-{suffix}"));
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE icon_mapping (page_url TEXT, icon_id INTEGER);
                 CREATE TABLE favicon_bitmaps (icon_id INTEGER, image_data BLOB, width INTEGER);
                 INSERT INTO icon_mapping VALUES ('https://example.com/', 1);
                 INSERT INTO favicon_bitmaps VALUES (1, x'010203', 16);",
            )
            .unwrap();
            drop(db);

            let icon = query(&path, URL);
            std::fs::remove_file(path).unwrap();
            assert_eq!(icon, Some(vec![1, 2, 3]), "{suffix}");
        }
    }

    #[test]
    fn skips_null_and_empty_image_data_rows() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let path = std::env::temp_dir().join(format!("waypoint-favicons-empty-{id:x}"));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE icon_mapping (page_url TEXT, icon_id INTEGER);
             CREATE TABLE favicon_bitmaps (icon_id INTEGER, image_data BLOB, width INTEGER);
             INSERT INTO icon_mapping VALUES ('https://example.com/', 1);
             INSERT INTO favicon_bitmaps VALUES (1, NULL, 64);
             INSERT INTO favicon_bitmaps VALUES (1, x'', 32);
             INSERT INTO favicon_bitmaps VALUES (1, x'0405', 16);",
        )
        .unwrap();
        drop(db);

        let icon = query(&path, "https://example.com/");
        std::fs::remove_file(path).unwrap();
        assert_eq!(icon, Some(vec![4, 5]));
    }

    #[test]
    fn formats_unc_paths_with_two_leading_slashes() {
        assert_eq!(
            sqlite_uri(Path::new(r"\\server\share\Profile\Favicons")),
            "file://server/share/Profile/Favicons?immutable=1"
        );
        assert_eq!(
            sqlite_uri(Path::new(r"C:\Users\me\Favicons")),
            "file:/C:/Users/me/Favicons?immutable=1"
        );
    }
}
