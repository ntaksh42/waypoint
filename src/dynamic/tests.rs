use super::*;

#[test]
fn recent_candidates_keep_the_newest_shortcut_for_each_target() {
    let make_item = |path: &str, modified| RecentItem {
        entry: PathEntry {
            name: path.into(),
            path: path.into(),
        },
        is_dir: false,
        modified,
    };
    let mut items = vec![
        make_item(r"C:\old.txt", 10),
        make_item(r"C:\other.txt", 20),
        make_item(r"C:\OLD.txt", 30),
    ];

    order_recent_items(&mut items);

    let timestamps: Vec<_> = items.iter().map(|item| item.modified).collect();
    assert_eq!(timestamps, [30, 20]);
}

#[test]
fn history_only_counts_a_new_recent_timestamp() {
    let item = RecentItem {
        entry: PathEntry {
            name: "file.txt".into(),
            path: "C:\\file.txt".into(),
        },
        is_dir: false,
        modified: 100,
    };
    let mut history = History::default();
    update_history(&mut history, std::slice::from_ref(&item));
    update_history(&mut history, std::slice::from_ref(&item));
    assert_eq!(history.entries["c:\\file.txt"].count, 1);
}

fn history_entry(last_used: u64) -> HistoryEntry {
    HistoryEntry {
        name: "x".into(),
        path: "x".into(),
        is_dir: true,
        count: 1,
        last_seen: last_used,
        last_used,
    }
}

#[test]
fn prune_history_drops_stale_and_excess_but_keeps_current_recent_items() {
    let now = 2 * HISTORY_MAX_AGE_SECS;
    let mut history = History::default();
    history.entries.insert("stale".into(), history_entry(1));
    // 今の Recent に載っている項目は古くても残す (残さないと毎回作り直して保存する)
    history
        .entries
        .insert("current/old".into(), history_entry(1));
    for i in 0..HISTORY_MAX_ENTRIES + 5 {
        history
            .entries
            .insert(format!("fresh/{i:05}"), history_entry(now - 10 + i as u64));
    }
    let recent = [RecentItem {
        entry: PathEntry {
            name: "old".into(),
            path: "current/old".into(),
        },
        is_dir: true,
        modified: 1,
    }];
    assert!(prune_history(&mut history, &recent, now));
    assert!(!history.entries.contains_key("stale"));
    assert!(history.entries.contains_key("current/old"));
    // 上限超過ぶんは最終利用が古いもの (fresh/00000 側) から落ちる
    assert!(!history.entries.contains_key("fresh/00000"));
    let newest = format!("fresh/{:05}", HISTORY_MAX_ENTRIES + 4);
    assert!(history.entries.contains_key(&newest));
    assert_eq!(history.entries.len(), HISTORY_MAX_ENTRIES);
    // 2 回目は変化なし
    assert!(!prune_history(&mut history, &recent, now));
}

#[test]
fn load_history_from_distinguishes_not_found_from_parse_and_io_errors() {
    let root = std::env::temp_dir().join(format!(
        "waypoint-dynamic-history-{:x}",
        windows::core::GUID::new().unwrap().to_u128()
    ));
    std::fs::create_dir_all(&root).unwrap();

    // 未作成は空の履歴として扱う。
    assert!(
        load_history_from(&root.join("missing.json"))
            .unwrap()
            .entries
            .is_empty()
    );

    // 破損した JSON はエラーを返す。
    let corrupt = root.join("corrupt.json");
    std::fs::write(&corrupt, "{broken").unwrap();
    assert!(load_history_from(&corrupt).is_err());

    // ディレクトリなど NotFound 以外の I/O エラーもエラーを返す。
    let dir = root.join("dir.json");
    std::fs::create_dir(&dir).unwrap();
    assert!(load_history_from(&dir).is_err());

    // UTF-8 BOM 付きは正常に読める。
    let bom = root.join("bom.json");
    std::fs::write(&bom, "\u{feff}{\"entries\":{}}").unwrap();
    assert!(load_history_from(&bom).unwrap().entries.is_empty());

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn flag_guard_resets_atomic_flag_on_panic() {
    static TEST_FLAG: AtomicBool = AtomicBool::new(false);
    TEST_FLAG.store(true, Ordering::Release);
    let _ = std::panic::catch_unwind(|| {
        let _guard = FlagGuard(&TEST_FLAG);
        panic!("simulated panic");
    });
    assert!(!TEST_FLAG.load(Ordering::Acquire));
}
