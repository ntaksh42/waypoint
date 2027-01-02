//! Quick Launch から登録する項目だけを現在の設定ファイルへ追記する。

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde_json::Value;

use super::{Config, Item, expand, parse_json, write_atomic, write_lock::ConfigWriteLock};

#[derive(PartialEq, Eq)]
pub(super) enum FavoriteKey {
    Path(String, bool),
    Shell(String),
}

pub(super) fn favorite_item_key(
    item: &Item,
    variables: &BTreeMap<String, String>,
) -> Option<FavoriteKey> {
    match item {
        Item::Folder { path, .. } | Item::File { path, .. } => {
            let (norm, expanded) = favorite_path_key(path, variables);
            Some(FavoriteKey::Path(norm, expanded))
        }
        Item::Shell { target, .. } => Some(FavoriteKey::Shell(normalize_shell_target(target))),
        _ => None,
    }
}

fn normalize_shell_target(target: &str) -> String {
    let trimmed = target.trim_start();
    if trimmed
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("shell:"))
    {
        trimmed.to_lowercase()
    } else if let Some(url) = crate::quick_launch::normalize_url_key(trimmed) {
        url
    } else {
        normalize_favorite_path(trimmed)
    }
}

pub(super) fn favorite_path_key(
    path: &str,
    variables: &BTreeMap<String, String>,
) -> (String, bool) {
    // 展開できなかった古い項目で、同じ実パスの登録を妨げない。
    let expanded = expand(path, variables);
    (
        normalize_favorite_path(expanded.as_deref().unwrap_or(path)),
        expanded.is_some(),
    )
}

/// 区切り文字を `\` に揃え、ルート (`C:\` や `\\server\share\`) 以外の末尾区切りを落とす。
fn normalize_favorite_path(path: &str) -> String {
    let mut normalized = path.replace('/', "\\").to_lowercase();
    let min_len = root_prefix_len(&normalized);
    while normalized.len() > min_len && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized
}

fn root_prefix_len(lower_backslash: &str) -> usize {
    let bytes = lower_backslash.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return 3;
    }
    if let Some(rest) = lower_backslash.strip_prefix("\\\\") {
        let mut parts = rest.splitn(3, '\\');
        if let (Some(server), Some(share)) = (parts.next(), parts.next())
            && !server.is_empty()
            && !share.is_empty()
        {
            let share_end = 2 + server.len() + 1 + share.len();
            return if bytes.get(share_end) == Some(&b'\\') {
                share_end + 1
            } else {
                share_end
            };
        }
    }
    1
}

pub(super) fn contains_path(
    items: &[Item],
    key: &FavoriteKey,
    variables: &BTreeMap<String, String>,
) -> bool {
    items.iter().any(|item| match item {
        Item::Submenu { items, .. } => contains_path(items, key, variables),
        _ => favorite_item_key(item, variables).as_ref() == Some(key),
    })
}

pub(crate) fn save_favorite(path: &Path, item: Item) -> io::Result<Option<Config>> {
    let _write = ConfigWriteLock::acquire(path)?;
    let original = match std::fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::read_to_string(path.with_extension("bak.json"))?
        }
        result => result?,
    };
    let mut config: Config = parse_json(&original).map_err(io::Error::other)?;
    let mut document: Value = parse_json(&original).map_err(io::Error::other)?;
    let raw_item = serde_json::to_value(&item).map_err(io::Error::other)?;
    if !config.add_item_if_new(item) {
        return Ok(None);
    }

    // Config の読込で検証済みなので、ファイル内の items は配列か未指定。
    let object = document
        .as_object_mut()
        .ok_or_else(|| io::Error::other("config.json is not an object"))?;
    let items = object
        .entry("items")
        .or_insert_with(|| Value::Array(Vec::new()));
    items
        .as_array_mut()
        .ok_or_else(|| io::Error::other("config.json items is not an array"))?
        .push(raw_item);
    let text = serde_json::to_string_pretty(&document).map_err(io::Error::other)?;
    write_atomic(path, &text)?;
    Ok(Some(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_a_favorite_keeps_recent_edits_and_unrecognized_fields() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-favorite-{id:x}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        std::fs::write(&path, r#"{"settings":{"future":true},"items":[{"type":"folder","name":"New","path":"C:\\new","future":42}]}"#).unwrap();
        let favorite = Item::Folder {
            name: "Added".into(),
            path: r"C:\added".into(),
            open: None,
            icon: None,
            show_branch: false,
        };

        let added = save_favorite(&path, favorite.clone()).unwrap();
        let duplicate = save_favorite(&path, favorite).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let saved: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(added.unwrap().item_paths(), [r"C:\new", r"C:\added"]);
        assert!(duplicate.is_none());
        assert_eq!(saved["items"][0]["future"], 42);
        assert_eq!(saved["settings"]["future"], true);
    }
}
