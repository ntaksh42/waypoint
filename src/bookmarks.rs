//! Chrome / Edge のブックマークを読む。
//!
//! `Bookmarks` は Chromium 系ブラウザ共通の JSON 形式なので、
//! パーサーは両ブラウザで共用する。プロファイルは既定 (`Default`) のみ扱う。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::url_key::duplicate_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub name: String,
    pub url: String,
    /// フォルダ階層 (例: "お気に入りバー > 仕事")。
    pub breadcrumb: String,
}

#[derive(Deserialize)]
struct BookmarksFile<'a> {
    #[serde(borrow)]
    roots: Roots<'a>,
}

#[derive(Deserialize)]
struct Roots<'a> {
    #[serde(borrow)]
    bookmark_bar: Option<Node<'a>>,
    #[serde(borrow)]
    other: Option<Node<'a>>,
    #[serde(borrow)]
    synced: Option<Node<'a>>,
}

#[derive(Deserialize)]
struct Node<'a> {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    #[serde(default, borrow)]
    children: Vec<&'a RawValue>,
}

/// ファイルごとの更新日時・サイズと、そのときに読み取った結果。
/// `Index::build` は設定の保存のたびに走るが、ブックマークは変わっていない
/// ことが大半なので、同じ内容なら JSON を読み直さない。
type Parsed = (SystemTime, u64, Vec<Bookmark>);
static CACHE: LazyLock<Mutex<HashMap<PathBuf, Parsed>>> = LazyLock::new(Mutex::default);

/// インストール済みの Chrome / Edge から既定プロファイルのブックマークを集める。
pub fn scan() -> Vec<Bookmark> {
    let mut bookmarks = Vec::new();
    for path in profile_paths() {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            bookmarks.extend(read_file(&path).unwrap_or_default());
            continue;
        };
        let len = metadata.len();
        let cached = CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&path)
            .filter(|(at, size, _)| *at == modified && *size == len)
            .map(|(_, _, parsed)| parsed.clone());
        if let Some(parsed) = cached {
            bookmarks.extend(parsed);
            continue;
        }
        // 読めなかった (書き込み中の壊れた JSON など) 結果は記憶しない
        let Some(parsed) = read_file(&path) else {
            continue;
        };
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path, (modified, len, parsed.clone()));
        bookmarks.extend(parsed);
    }
    dedup(bookmarks)
}

/// 同じ URL (`duplicate_key` 基準) は 1 件に畳む。Chrome と Edge の両方にある場合など。
/// 代表は最初のもの。名前が空なら、名前のある後続で置き換える。
fn dedup(bookmarks: Vec<Bookmark>) -> Vec<Bookmark> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Bookmark> = Vec::with_capacity(bookmarks.len());
    for bookmark in bookmarks {
        match index.entry(duplicate_key(&bookmark.url)) {
            std::collections::hash_map::Entry::Occupied(slot) => {
                let known = &mut out[*slot.get()];
                if known.name.is_empty() && !bookmark.name.is_empty() {
                    *known = bookmark;
                }
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(out.len());
                out.push(bookmark);
            }
        }
    }
    out
}

fn read_file(path: &Path) -> Option<Vec<Bookmark>> {
    let text = fs::read_to_string(path).ok()?;
    match parse_bookmarks(&text) {
        Ok(bookmarks) => Some(bookmarks),
        Err(e) => {
            // ブラウザが書き込み中に読むと壊れた JSON を掴むことがある。
            // 無言でスキップすると「ブックマークが急に消えた」ように
            // 見えるだけで原因が追えないため、診断用に 1 行残す
            crate::panic_log::record(&format!(
                "bookmarks: failed to parse {}: {e}",
                path.display()
            ));
            None
        }
    }
}

fn parse_bookmarks(text: &str) -> serde_json::Result<Vec<Bookmark>> {
    // Chromium の同期上限 (200 階層) を読み込めるようにしつつ、再解析の回数を制限する。
    const MAX_DEPTH: usize = 256;

    let file: BookmarksFile<'_> = serde_json::from_str(text)?;
    let mut bookmarks = Vec::new();
    for root in [file.roots.bookmark_bar, file.roots.other, file.roots.synced]
        .into_iter()
        .flatten()
    {
        // ルート自体の名前 ("お気に入りバー" など) はパンくずに出さない
        let mut parents = Vec::new();
        let mut levels = vec![(true, root.children.into_iter())];
        // 各回で直接の子だけを解釈する。深いツリーでも JSON の再帰上限に達しない。
        while let Some((visible, children)) = levels.last_mut() {
            let Some(child) = children.next() else {
                if *visible {
                    parents.pop();
                }
                levels.pop();
                continue;
            };
            // 壊れた個別ノード (name / type 欠損や null) でブラウザ全体のブックマークを落とさない
            let Ok(Node {
                name,
                kind,
                url,
                children,
            }) = serde_json::from_str(child.get())
            else {
                continue;
            };
            let folder = *visible && kind == "folder";
            if folder && !children.is_empty() {
                parents.push(name);
            } else if *visible
                && kind == "url"
                && let Some(url) = url
            {
                bookmarks.push(Bookmark {
                    name,
                    url,
                    breadcrumb: parents.join(" > "),
                });
            }

            if !children.is_empty() {
                if levels.len() > MAX_DEPTH {
                    return Err(serde::de::Error::custom("bookmark tree is too deep"));
                }
                levels.push((folder, children.into_iter()));
            }
        }
    }
    Ok(bookmarks)
}

fn profile_paths() -> Vec<PathBuf> {
    let Some(local) = dirs::data_local_dir() else {
        return Vec::new();
    };
    [
        local.join("Google\\Chrome\\User Data\\Default\\Bookmarks"),
        local.join("Microsoft\\Edge\\User Data\\Default\\Bookmarks"),
    ]
    .into_iter()
    .filter(|path| path.exists())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_merges_same_page_across_browsers_and_prefers_a_named_one() {
        let bookmark = |name: &str, url: &str| Bookmark {
            name: name.into(),
            url: url.into(),
            breadcrumb: String::new(),
        };
        let merged = dedup(vec![
            bookmark("", "https://example.com/a"),
            bookmark("A", "http://example.com/a/?utm_source=x"),
            bookmark("Upper", "https://example.com/Foo"),
            bookmark("Lower", "https://example.com/foo"),
        ]);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].name, "A");
    }

    #[test]
    fn skips_malformed_bookmark_nodes_without_dropping_siblings() {
        let bookmarks = parse_bookmarks(
            r#"{
                "roots": {
                    "bookmark_bar": {
                        "name": "Bookmarks bar",
                        "type": "folder",
                        "children": [
                            { "name": null, "type": "url", "url": "https://bad.example/" },
                            { "type": "url", "url": "https://missing-name.example/" },
                            { "name": "Missing type", "url": "https://missing-type.example/" },
                            { "name": "Valid", "type": "url", "url": "https://valid.example/" }
                        ]
                    },
                    "other": { "name": "Other", "type": "folder", "children": [] },
                    "synced": { "name": "Synced", "type": "folder", "children": [] }
                }
            }"#,
        )
        .unwrap();

        assert_eq!(
            bookmarks,
            vec![Bookmark {
                name: "Valid".into(),
                url: "https://valid.example/".into(),
                breadcrumb: String::new(),
            }]
        );
    }

    #[test]
    fn flattens_nested_folders_into_a_breadcrumb() {
        let bookmarks = parse_bookmarks(
            r#"{
                "roots": {
                    "bookmark_bar": {
                        "name": "Bookmarks bar",
                        "type": "folder",
                        "children": [
                            {
                                "name": "Work",
                                "type": "folder",
                                "children": [
                                    { "name": "GitHub", "type": "url", "url": "https://github.com/" }
                                ]
                            },
                            { "name": "Example", "type": "url", "url": "https://example.com/" }
                        ]
                    },
                    "other": { "name": "Other", "type": "folder", "children": [] },
                    "synced": { "name": "Synced", "type": "folder", "children": [] }
                }
            }"#,
        )
        .unwrap();

        assert_eq!(
            bookmarks,
            vec![
                Bookmark {
                    name: "GitHub".into(),
                    url: "https://github.com/".into(),
                    breadcrumb: "Work".into(),
                },
                Bookmark {
                    name: "Example".into(),
                    url: "https://example.com/".into(),
                    breadcrumb: "".into(),
                },
            ]
        );
    }

    #[test]
    fn reads_a_profile_with_two_hundred_nested_folders() {
        let folder = r#"{"name":"Folder","type":"folder","children":["#;
        let url = r#"{"name":"Deep link","type":"url","url":"https://example.com/"}"#;
        let json = format!(
            r#"{{"roots":{{"bookmark_bar":{}{}{}{}{}}}}}"#,
            folder,
            folder.repeat(200),
            url,
            "]}".repeat(200),
            "]}",
        );
        let path = std::env::temp_dir().join(format!(
            "waypoint-deep-bookmarks-{}-{:?}",
            std::process::id(),
            std::thread::current().id(),
        ));
        fs::write(&path, json).unwrap();
        let bookmarks = read_file(&path);
        fs::remove_file(path).unwrap();

        assert_eq!(
            bookmarks.unwrap(),
            vec![Bookmark {
                name: "Deep link".into(),
                url: "https://example.com/".into(),
                breadcrumb: vec!["Folder"; 200].join(" > "),
            }],
        );
    }
}
