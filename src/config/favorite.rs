//! Quick Launch から登録する項目だけを現在の設定ファイルへ追記する。

use std::io;
use std::path::Path;

use serde_json::Value;

use super::{Config, Item, write_atomic, write_lock::ConfigWriteLock};

pub(crate) fn save_favorite(path: &Path, item: Item) -> io::Result<Option<Config>> {
    let _write = ConfigWriteLock::acquire(path)?;
    let original = match std::fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::read_to_string(path.with_extension("bak.json"))?
        }
        result => result?,
    };
    let mut config: Config = serde_json::from_str(&original).map_err(io::Error::other)?;
    let mut document: Value = serde_json::from_str(&original).map_err(io::Error::other)?;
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
