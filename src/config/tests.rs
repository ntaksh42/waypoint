//! `config` のテスト。本体が 500 行規約を超えたため分離した。

use crate::config::{Config, MonitorChoice, merge_shared_settings_text, write_atomic};

#[test]
fn atomic_write_replaces_an_existing_file() {
    let root = std::env::temp_dir().join(format!(
        "waypoint-atomic-write-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("data.json");

    write_atomic(&path, "first").unwrap();
    write_atomic(&path, "second").unwrap();
    write_atomic(&path, "third").unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "third");
    assert_eq!(
        std::fs::read_to_string(root.join("data.bak.json")).unwrap(),
        "second"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_settings_override_quick_launch_hotkey_from_config() {
    let mut cfg = Config::default();
    assert_eq!(cfg.settings.quick_launch.hotkey, "Alt+Space");

    let shared_text = serde_json::to_string(&{
        let mut settings = cfg.settings.clone();
        settings.quick_launch.hotkey = "Ctrl+Alt+Space".to_string();
        settings
    })
    .unwrap();

    merge_shared_settings_text(&mut cfg, &shared_text);

    assert_eq!(cfg.settings.quick_launch.hotkey, "Ctrl+Alt+Space");
}

#[test]
fn invalid_shared_settings_text_leaves_config_untouched() {
    let mut cfg = Config::default();
    let original_hotkey = cfg.settings.quick_launch.hotkey.clone();

    merge_shared_settings_text(&mut cfg, "not valid json");

    assert_eq!(cfg.settings.quick_launch.hotkey, original_hotkey);
}

/// `monitor` は後から足した設定なので、既存の config.json (キーが無い) を
/// 読んでも既定の `primary` で通ること。ここが壊れるとパース失敗で
/// 設定全体が既定へ戻る。
#[test]
fn monitor_defaults_to_primary_when_absent() {
    let cfg: Config = serde_json::from_str(r#"{"settings":{"quickLaunch":{}}}"#).unwrap();
    assert_eq!(cfg.settings.quick_launch.monitor, MonitorChoice::Primary);
}

#[test]
fn monitor_round_trips_through_json() {
    let mut cfg = Config::default();
    cfg.settings.quick_launch.monitor = MonitorChoice::Cursor;

    let text = serde_json::to_string(&cfg).unwrap();
    assert!(text.contains(r#""monitor":"cursor""#));

    let parsed: Config = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed.settings.quick_launch.monitor, MonitorChoice::Cursor);
}

#[test]
fn editor_command_defaults_to_code_when_absent() {
    let cfg: Config = serde_json::from_str(r#"{"settings":{"quickLaunch":{}}}"#).unwrap();
    assert_eq!(cfg.settings.quick_launch.editor_command, "code");
}

#[test]
fn shared_settings_do_not_affect_items_or_variables() {
    let mut cfg = Config::default();
    cfg.variables
        .insert("Proj".to_string(), "D:\\work".to_string());
    let original_items_len = cfg.items.len();

    let shared_text = serde_json::to_string(&cfg.settings).unwrap();
    merge_shared_settings_text(&mut cfg, &shared_text);

    assert_eq!(cfg.items.len(), original_items_len);
    assert_eq!(cfg.variables.get("Proj").unwrap(), "D:\\work");
}

/// Azure DevOps の監視プロジェクトに組織名・プロジェクト名が欠けていても、
/// config 全体のパースは通ること。
///
/// 必須フィールド扱いだと、設定画面の Import などで壊れた項目が 1 件
/// 混ざるだけで `serde` が config 全体を弾き、常駐部が `.bak` へ退避して
/// 既定設定で再シードする (= 登録したフォルダが丸ごと消える)。欠けた項目は
/// `valid_project` が同期・検索から外すので、読み飛ばすほうが実害が小さい。
#[test]
fn azure_project_missing_organization_does_not_fail_the_whole_config() {
    let text = r#"{
        "settings": {
            "quickLaunch": {
                "azureDevops": {
                    "enabled": true,
                    "projects": [
                        { "project": "Waypoint" },
                        { "organization": "contoso", "project": "Waypoint" }
                    ]
                }
            }
        }
    }"#;

    let config: Config = serde_json::from_str(text).expect("config は読めること");
    let projects = &config.settings.quick_launch.azure_devops.projects;
    assert_eq!(projects.len(), 2);
    assert_eq!(projects[0].organization, "");
    assert_eq!(projects[1].organization, "contoso");
}

fn folder(name: &str, path: &str) -> crate::config::Item {
    crate::config::Item::Folder {
        name: name.to_string(),
        path: path.to_string(),
        open: None,
        icon: None,
        show_branch: false,
    }
}

#[test]
fn find_missing_skips_paths_whose_root_is_unavailable() {
    use std::path::Path;
    let paths = vec![
        r"C:\gone".to_string(),
        r"C:\here".to_string(),
        r"E:\unplugged".to_string(),
        r"\\server\share\gone".to_string(),
        r"relative\path".to_string(),
    ];
    let existing = [r"C:\", r"C:\here", r"\\server\share\"];
    let exists = |p: &Path| Ok(existing.iter().any(|e| Path::new(e) == p));

    let missing = crate::config::find_missing(&paths, exists);

    assert_eq!(missing, vec![r"C:\gone", r"\\server\share\gone"]);
}

#[test]
fn remove_paths_removes_matching_items_inside_submenus() {
    let mut cfg = Config::default();
    cfg.variables
        .insert("ROOT".to_string(), r"C:\work".to_string());
    cfg.items = vec![
        folder("Keep", r"C:\keep"),
        crate::config::Item::Submenu {
            name: "Sub".to_string(),
            items: vec![folder("Gone", r"{ROOT}\gone"), folder("Keep2", r"C:\keep2")],
            show_branch: false,
        },
    ];

    assert_eq!(
        cfg.item_paths(),
        vec![r"C:\keep", r"C:\work\gone", r"C:\keep2"]
    );
    let mut document = serde_json::to_value(&cfg).unwrap();
    let removed =
        super::prune::prune_document(&mut document, &mut cfg, &[r"C:\work\gone".to_string()])
            .unwrap();

    assert_eq!(
        removed,
        vec![("Gone".to_string(), r"C:\work\gone".to_string())]
    );
    assert_eq!(cfg.item_paths(), vec![r"C:\keep", r"C:\keep2"]);
}

#[test]
fn favorites_deduplicate_unicode_paths_ignoring_case() {
    let mut cfg = Config::default();
    cfg.items.push(folder("Project", r"C:\Ärger"));
    assert!(!cfg.add_item_if_new(folder("Again", r"c:\ärger")));
    assert_eq!(cfg.items.len(), 1);
}

#[test]
fn pruning_keeps_existing_case_distinct_paths() {
    let mut cfg = Config {
        items: vec![
            folder("Existing", r"C:\workspace\Project"),
            folder("Missing", r"C:\workspace\project"),
        ],
        ..Config::default()
    };
    let missing = crate::config::find_missing(&cfg.item_paths(), |path| {
        Ok(path.as_os_str() != r"C:\workspace\project")
    });

    assert_eq!(missing, [r"C:\workspace\project"]);
    let mut document = serde_json::to_value(&cfg).unwrap();
    assert_eq!(
        super::prune::prune_document(&mut document, &mut cfg, &missing)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(cfg.item_paths(), [r"C:\workspace\Project"]);
}

#[test]
fn find_missing_probes_each_root_once_and_checks_in_parallel() {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let paths: Vec<String> = (0..8).map(|i| format!(r"\\slow\share\gone{i}")).collect();
    let root_probes = AtomicUsize::new(0);
    let running = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let exists = |p: &Path| {
        if p == Path::new(r"\\slow\share\") {
            root_probes.fetch_add(1, Ordering::SeqCst);
            return Ok(true);
        }
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(30));
        running.fetch_sub(1, Ordering::SeqCst);
        Ok(false)
    };

    let missing = crate::config::find_missing(&paths, exists);

    assert_eq!(missing, paths, "元の順序のまま全件が返る");
    assert_eq!(
        root_probes.load(Ordering::SeqCst),
        1,
        "ルートは 1 回だけ確認"
    );
    assert!(peak.load(Ordering::SeqCst) > 1, "存在確認が並列に走る");
}

#[test]
fn find_missing_keeps_paths_whose_check_failed() {
    use std::io::{Error, ErrorKind};
    use std::path::Path;
    let paths = vec![r"C:\denied\item".to_string(), r"C:\gone".to_string()];
    // ルートは見えるが、本体の確認がアクセス拒否で失敗する
    let exists = |p: &Path| {
        if p == Path::new(r"C:\") {
            Ok(true)
        } else if p.starts_with(r"C:\denied") {
            Err(Error::from(ErrorKind::PermissionDenied))
        } else {
            Ok(false)
        }
    };

    let missing = crate::config::find_missing(&paths, exists);

    assert_eq!(missing, vec![r"C:\gone"], "I/O エラーは削除しない");
}

#[test]
fn find_missing_skips_root_whose_check_failed() {
    use std::io::{Error, ErrorKind};
    let paths = vec![r"\\server\share\gone".to_string()];
    let exists = |_: &std::path::Path| Err(Error::from(ErrorKind::PermissionDenied));

    assert!(crate::config::find_missing(&paths, exists).is_empty());
}
#[test]
fn seeding_missing_config_preserves_the_existing_shared_settings_file() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-config-seed-{id:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let shared_path = dir.join("shared.json");
    let original = r#"{"pruneMissingItems":false,"futureSetting":{"retained":true}}"#;
    std::fs::write(&shared_path, original).unwrap();

    let result = super::load_at(&path);

    let shared = std::fs::read_to_string(shared_path).unwrap();
    let seeded = std::fs::read_to_string(path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let super::LoadOutcome::Created(config) = result else {
        panic!("a missing configuration should be created");
    };
    assert!(!config.settings.prune_missing_items);
    assert!(
        !serde_json::from_str::<super::Config>(&seeded)
            .unwrap()
            .settings
            .prune_missing_items
    );
    assert_eq!(shared, original);
}

#[test]
fn a_stale_initialization_cannot_overwrite_another_writers_config() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-config-seed-race-{id:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    assert!(!path.exists());
    let defaults = Config::default();

    let concurrent = r#"{"items":[],"futureOption":true}"#;
    std::fs::write(&path, concurrent).unwrap();
    let seeded = super::save_at(&path, &defaults, true);

    let actual = std::fs::read_to_string(path).unwrap();
    let initialized_shared = dir.join("shared.json").exists();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(actual, concurrent);
    assert_eq!(
        seeded.unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert!(!initialized_shared);
}

#[test]
fn windows_edited_configuration_accepts_a_utf8_byte_order_mark() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-config-bom-{id:x}"));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("config.json");
    let shared = dir.join("shared.json");
    std::fs::write(
        &path,
        concat!(
            "\u{feff}",
            r#"{"items":[{"type":"folder","name":"Work","path":"C:\\work"}]}"#
        ),
    )
    .unwrap();
    std::fs::write(&shared, "\u{feff}{\"pruneMissingItems\":false}").unwrap();

    let loaded = super::load_at(&path);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(shared).unwrap();
    std::fs::remove_dir(dir).unwrap();

    let super::LoadOutcome::Loaded(config) = loaded else {
        panic!("configuration written with a UTF-8 BOM should load");
    };
    assert_eq!(config.item_paths(), [r"C:\work"]);
    assert!(!config.settings.prune_missing_items);
}

#[test]
fn write_atomic_cleans_up_temp_file_on_failure() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-atomic-fail-{id:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    // 置換先をディレクトリにすると rename/ReplaceFileW が失敗する。
    let target = dir.join("config.json");
    std::fs::create_dir(&target).unwrap();
    let tmp = target.with_extension("json.tmp");

    assert!(write_atomic(&target, "payload").is_err());
    assert!(!tmp.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_at_returns_failed_on_non_not_found_metadata_error() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-load-err-{id:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    // 親がファイルなので symlink_metadata は NotFound ではなく別エラーになる。
    let blocker = dir.join("file");
    std::fs::write(&blocker, "x").unwrap();
    let invalid = blocker.join("config.json");

    let outcome = super::load_at(&invalid);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(matches!(outcome, super::LoadOutcome::Failed(_)));
}

#[test]
fn favorite_path_key_normalizes_separators_and_trailing_slashes() {
    let vars = std::collections::BTreeMap::new();
    let key = |p| super::favorite::favorite_path_key(p, &vars);

    assert_eq!(key(r"C:\Work\"), key("c:/work"));
    assert_eq!(key(r"C:\Work\\"), key(r"C:\work"));
    assert_eq!(key(r"C:\"), (r"c:\".to_string(), true));
    assert_eq!(key("C:/"), (r"c:\".to_string(), true));
    assert_eq!(
        key(r"\\server\share\"),
        (r"\\server\share\".to_string(), true)
    );
    assert_eq!(
        key("//Server/Share/"),
        (r"\\server\share\".to_string(), true)
    );
    assert_eq!(key(r"\\server\share\dir\"), key("//SERVER/SHARE/dir"));
}

#[test]
fn save_at_fails_and_leaves_config_untouched_when_shared_json_cannot_be_replaced() {
    let id = windows::core::GUID::new().unwrap().to_u128();
    let dir = std::env::temp_dir().join(format!("waypoint-save-shared-fail-{id:x}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let shared = dir.join("shared.json");
    let original = r#"{"items":[]}"#;
    std::fs::write(&path, original).unwrap();
    // shared.json をディレクトリにして置換失敗を起こす。
    std::fs::create_dir(&shared).unwrap();

    let mut cfg = Config::default();
    cfg.settings.prune_missing_items = false;
    let err = super::save_at(&path, &cfg, false);
    let actual = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(err.is_err());
    assert_eq!(actual, original);
}

#[test]
fn favorites_deduplicate_shell_targets_and_preserve_url_path_case() {
    let shell = |name: &str, target: &str| crate::config::Item::Shell {
        name: name.to_string(),
        target: target.to_string(),
    };
    let mut cfg = Config::default();
    assert!(cfg.add_item_if_new(shell("This PC", "shell:MyComputerFolder")));
    assert!(!cfg.add_item_if_new(shell("Dup", "  SHELL:mycomputerfolder")));
    assert!(cfg.add_item_if_new(shell("Upper", "https://example.com/Repo?Key=A")));
    assert!(!cfg.add_item_if_new(shell("SameHost", "HTTPS://EXAMPLE.COM/Repo?Key=A")));
    assert!(cfg.add_item_if_new(shell("Lower", "https://example.com/repo?Key=a")));
    assert_eq!(cfg.items.len(), 3);
}
