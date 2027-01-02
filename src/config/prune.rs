//! 存在しなくなった `folder` / `file` 項目の削除 (FR-7.8)。
//!
//! 存在確認はファイル I/O (ネットワークパスでは数秒固まりうる) なので、
//! 呼び出し側は `item_paths` で集めたパスを `find_missing` へ別スレッドで
//! 渡し、結果だけを UI スレッドで設定に反映する。

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Config, Item, expand, parse_json};
use serde_json::Value;

/// 自動削除する前の `config.json` の退避名 (FR-7.8)。1 世代だけ残す。
const PRUNED_BACKUP_NAME: &str = "config.pruned.bak";

pub(crate) struct PrunedConfig {
    pub(crate) config: Config,
    pub(crate) removed: Vec<(String, String)>,
}

fn read_config_or_backup(config_path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(config_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::read_to_string(config_path.with_extension("bak.json"))
        }
        result => result,
    }
}

pub(crate) fn save_pruned_config(
    config_path: &Path,
    before: &Config,
    missing: &[String],
) -> std::io::Result<Option<PrunedConfig>> {
    let _write = super::write_lock::ConfigWriteLock::acquire(config_path)?;
    let original = read_config_or_backup(config_path)?;
    let mut on_disk: Config = parse_json(&original).map_err(std::io::Error::other)?;
    if let Ok(shared) = std::fs::read_to_string(config_path.with_file_name("shared.json")) {
        super::merge_shared_settings_text(&mut on_disk, &shared);
    }
    // 設定画面が保存してから再読込の通知を処理するまでの間は、古い設定を保存しない。
    if &on_disk != before {
        return Ok(None);
    }
    // 設定画面や他のバージョンが保存した、現行の Config 型にないフィールドも残す。
    let mut document = parse_json(&original).map_err(std::io::Error::other)?;
    let removed = prune_document(&mut document, &mut on_disk, missing)?;
    if removed.is_empty() {
        return Ok(None);
    }
    let text = serde_json::to_string_pretty(&document).map_err(std::io::Error::other)?;
    if read_config_or_backup(config_path)? != original {
        return Ok(None);
    }
    // config.json の置換に失敗したときに前世代の config.pruned.bak を失わないよう、
    // 一時ファイルへ書き出して同期し、本体更新の成功後にだけ差し替える。
    let backup_path = config_path.with_file_name(PRUNED_BACKUP_NAME);
    let backup_tmp = config_path.with_file_name("config.pruned.bak.tmp");
    super::write_synced(&backup_tmp, &original)?;
    if let Err(e) = super::write_atomic(config_path, &text) {
        let _ = std::fs::remove_file(&backup_tmp);
        return Err(e);
    }
    if let Err(e) = super::replace_atomic(&backup_tmp, &backup_path, None) {
        let _ = std::fs::remove_file(&backup_tmp);
        crate::panic_log::record(&format!("failed to update {PRUNED_BACKUP_NAME}: {e}"));
    }
    Ok(Some(PrunedConfig {
        config: on_disk,
        removed,
    }))
}

/// 自動削除を知らせる通知の本文。件数と先頭の項目名を出す。
pub fn pruned_message(removed: &[(String, String)]) -> Option<String> {
    let (first, _) = removed.first()?;
    // 通知の本文は 255 文字で切れるので、長い名前は詰める
    let first: String = first.chars().take(80).collect();
    Some(match removed.len() {
        1 => format!("Removed \"{first}\" because its target no longer exists."),
        count => {
            format!("Removed {count} items whose targets no longer exist, including \"{first}\".")
        }
    })
}

impl Config {
    /// 存在確認の対象になる展開済みパス (メニュー階層全体)。
    /// 変数を解決できない項目は判定しようがないので含めない。
    pub fn item_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        collect_paths(&self.items, &self.variables, &mut paths);
        paths
    }
}

pub(super) fn prune_document(
    document: &mut Value,
    config: &mut Config,
    missing: &[String],
) -> std::io::Result<Vec<(String, String)>> {
    let Some(items) = document.get_mut("items").and_then(Value::as_array_mut) else {
        return Ok(Vec::new());
    };
    // 大文字小文字を区別するディレクトリもあるため、確認時の表記で照合する。
    let missing: HashSet<&str> = missing.iter().map(String::as_str).collect();
    let mut removed = Vec::new();
    remove_in(items, &config.variables, &missing, &mut removed);
    config.items =
        serde_json::from_value(Value::Array(items.clone())).map_err(std::io::Error::other)?;
    Ok(removed)
}

fn collect_paths(items: &[Item], vars: &BTreeMap<String, String>, out: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Folder { path, .. } | Item::File { path, .. } => {
                if let Some(path) = expand(path, vars) {
                    out.push(path);
                }
            }
            Item::Submenu { items, .. } => collect_paths(items, vars, out),
            _ => {}
        }
    }
}

fn remove_in(
    items: &mut Vec<Value>,
    vars: &BTreeMap<String, String>,
    missing: &HashSet<&str>,
    removed: &mut Vec<(String, String)>,
) {
    items.retain(|item| {
        if matches!(
            item.get("type").and_then(Value::as_str),
            Some("folder" | "file")
        ) && let Some(name) = item.get("name").and_then(Value::as_str)
            && let Some(path) = item.get("path").and_then(Value::as_str)
            && let Some(expanded) = expand(path, vars)
            && missing.contains(expanded.as_str())
        {
            removed.push((name.to_string(), expanded));
            return false;
        }
        true
    });
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("submenu")
            && let Some(items) = item.get_mut("items").and_then(Value::as_array_mut)
        {
            remove_in(items, vars, missing, removed);
        }
    }
}

/// 存在確認を並列に走らせるスレッド数。到達できないネットワークパスは 1 件
/// で数秒固まるため、直列だとその間ほかの確認が全部待たされる。
const EXISTS_THREADS: usize = 4;

/// `paths` のうち「ルートは存在するのに本体が無い」ものを返す。
/// ルートが見えない (ドライブ未接続・VPN 切断) 場合と相対パスは
/// 一時的な不在と区別できないので判定しない。
///
/// `exists` は `Path::try_exists` 相当で、確実に無い (`Ok(false)`) ものだけを
/// 削除対象にする。アクセス拒否などの I/O エラーは不在と区別できないので残す。
///
/// ルートはパスごとではなく種類ごとに 1 回だけ確認する (到達できない共有に
/// 属する項目が複数あっても、固まるのは 1 回で済む)。確認は並列で行う。
pub fn find_missing(
    paths: &[String],
    exists: impl Fn(&Path) -> std::io::Result<bool> + Sync,
) -> Vec<String> {
    let roots: Vec<Option<PathBuf>> = paths
        .iter()
        .map(|path| root_of(Path::new(path.as_str())))
        .collect();
    let mut unique: Vec<&PathBuf> = roots.iter().flatten().collect();
    unique.sort();
    unique.dedup();
    let reachable: HashSet<&PathBuf> = unique
        .iter()
        .copied()
        .zip(par_map(&unique, |root| matches!(exists(root), Ok(true))))
        .filter_map(|(root, alive)| alive.then_some(root))
        .collect();

    let candidates: Vec<usize> = (0..paths.len())
        .filter(|&index| {
            roots[index]
                .as_ref()
                .is_some_and(|root| reachable.contains(root))
        })
        .collect();
    let gone = par_map(&candidates, |&index| {
        matches!(exists(Path::new(paths[index].as_str())), Ok(false))
    });
    candidates
        .into_iter()
        .zip(gone)
        .filter(|(_, gone)| *gone)
        .map(|(index, _)| paths[index].clone())
        .collect()
}

/// `items` の各要素に `f` を並列に適用し、元の順序で結果を返す。
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..EXISTS_THREADS.min(items.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    let result = f(item);
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((index, result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

/// `C:\foo` → `C:\`、`\\server\share\foo` → `\\server\share\`。
fn root_of(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    let prefix = match components.next()? {
        Component::Prefix(prefix) => prefix,
        _ => return None,
    };
    if components.next() != Some(Component::RootDir) {
        return None;
    }
    let mut root = PathBuf::from(prefix.as_os_str());
    root.push(Component::RootDir);
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pruning_does_not_overwrite_a_config_saved_after_the_scan_started() {
        let root = std::env::temp_dir().join(format!(
            "waypoint-prune-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let before: Config = serde_json::from_str(
            r#"{"items":[{"type":"folder","name":"Missing","path":"C:\\missing"}]}"#,
        )
        .unwrap();
        let changed = r#"{"items":[{"type":"folder","name":"New favorite","path":"C:\\new"}]}"#;
        std::fs::write(&path, changed).unwrap();

        let applied = save_pruned_config(&path, &before, &[r"C:\missing".to_string()]).unwrap();
        let on_disk = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(applied.is_none());
        assert_eq!(on_disk, changed);
    }

    #[test]
    fn pruning_preserves_fields_not_understood_by_this_version() {
        let root =
            std::env::temp_dir().join(format!("waypoint-prune-unknown-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let original = r#"{
            "futureRoot": true,
            "settings": {"futureSetting": 9},
            "items": [{"type":"submenu","name":"Nested","futureMenu":1,"items":[
                {"type":"folder","name":"Missing","path":"C:\\missing"},
                {"type":"folder","name":"Keep","path":"C:\\keep","futureItem":2}
            ]}]
        }"#;
        std::fs::write(&path, original).unwrap();
        let before: Config = serde_json::from_str(original).unwrap();
        let applied = save_pruned_config(&path, &before, &[r"C:\missing".to_string()]).unwrap();
        let result: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let backup = std::fs::read_to_string(root.join(PRUNED_BACKUP_NAME)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(applied.unwrap().config.item_paths(), [r"C:\keep"]);
        assert_eq!(backup, original);
        assert_eq!(result["futureRoot"], true);
        assert_eq!(result["settings"]["futureSetting"], 9);
        assert_eq!(result["items"][0]["futureMenu"], 1);
        let children = result["items"][0]["items"].as_array().unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["futureItem"], 2);
    }

    #[test]
    fn pruning_falls_back_to_backup_when_config_is_missing() {
        let root = std::env::temp_dir().join(format!(
            "waypoint-prune-bak-{:x}",
            windows::core::GUID::new().unwrap().to_u128()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let bak = path.with_extension("bak.json");
        let original = r#"{"items":[{"type":"folder","name":"Missing","path":"C:\\missing"},{"type":"folder","name":"Keep","path":"C:\\keep"}]}"#;
        std::fs::write(&bak, original).unwrap();
        let before: Config = serde_json::from_str(original).unwrap();

        let applied = save_pruned_config(&path, &before, &[r"C:\missing".to_string()]).unwrap();
        let saved: Config = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let pruned_backup = std::fs::read_to_string(root.join(PRUNED_BACKUP_NAME)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(applied.unwrap().config.item_paths(), [r"C:\keep"]);
        assert_eq!(saved.item_paths(), [r"C:\keep"]);
        assert_eq!(pruned_backup, original);
    }

    #[test]
    fn failed_pruned_save_preserves_previous_pruned_backup() {
        let root = std::env::temp_dir().join(format!(
            "waypoint-prune-preserve-bak-{:x}",
            windows::core::GUID::new().unwrap().to_u128()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let original = r#"{"items":[{"type":"folder","name":"Missing","path":"C:\\missing"}]}"#;
        std::fs::write(&path, original).unwrap();
        let pruned_bak = root.join(PRUNED_BACKUP_NAME);
        std::fs::write(&pruned_bak, "previous-generation").unwrap();
        // write_atomic が置換に使う tmp パスをディレクトリにして失敗させる。
        std::fs::create_dir(path.with_extension("json.tmp")).unwrap();
        let before: Config = serde_json::from_str(original).unwrap();

        assert!(save_pruned_config(&path, &before, &[r"C:\missing".to_string()]).is_err());
        assert_eq!(
            std::fs::read_to_string(&pruned_bak).unwrap(),
            "previous-generation"
        );
        assert!(!root.join("config.pruned.bak.tmp").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
