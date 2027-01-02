use super::*;

#[test]
fn concurrent_selections_each_increase_the_persisted_count() {
    const COUNT: usize = 12;
    let root = std::env::temp_dir().join(format!(
        "waypoint-history-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let path = root.join("history.json");
    let gate = std::sync::Barrier::new(COUNT);
    let key = r"folder|c:\project";
    let recorder = HistoryRecorder::default();
    let entry = Entry {
        name: "Project".into(),
        path: r"c:\project".into(),
        breadcrumb: String::new(),
        action: Action::OpenFolder(crate::config::OpenMode::Reuse),
        branch: None,
        azure: None,
    };
    std::thread::scope(|scope| {
        for _ in 0..COUNT {
            scope.spawn(|| {
                gate.wait();
                recorder.record(key.into(), pick_key("proj", &entry), &path);
            });
        }
    });
    let count = load_from(&path)
        .unwrap()
        .entries
        .get(key)
        .map(|entry| entry.count);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(count, Some(COUNT as u64));
    let ranking = recorder
        .latest()
        .expect("saved history must be available to the launcher");
    assert_eq!(
        ranking.rank_lower(&entry, &entry.path).0,
        u64::MAX - COUNT as u64
    );
    // 同じ選択を検索語との組でも数え、同じ語のときだけ反映する
    let picked = ranking.for_query("Proj ").pick_rank(&entry, &entry.path);
    assert_eq!(picked.0, u64::MAX - COUNT as u64);
    assert_eq!(
        ranking.for_query("pro").pick_rank(&entry, &entry.path),
        UNUSED
    );
}

#[test]
fn history_without_query_picks_still_loads() {
    let text = r#"{"entries":{"folder|c:\\project":{"count":2,"last_used":5}}}"#;
    let history: History = serde_json::from_str(text).unwrap();
    assert_eq!(history.entries.len(), 1);
    assert!(history.query_picks.is_empty());
}

#[test]
fn prune_caps_query_picks_oldest_first() {
    let now = 2 * MAX_AGE_SECS;
    let mut history = History {
        query_picks: history_of(MAX_QUERY_PICKS + 1, now).entries,
        ..History::default()
    };
    let oldest = history
        .query_picks
        .iter()
        .min_by_key(|(_, record)| record.last_used)
        .map(|(key, _)| key.clone())
        .unwrap();
    prune(&mut history, now);
    assert_eq!(history.query_picks.len(), MAX_QUERY_PICKS);
    assert!(!history.query_picks.contains_key(&oldest));
}

#[test]
fn every_recorded_kind_survives_reload() {
    for action in [
        Action::OpenInTerminal,
        Action::OpenInEditor("code".into()),
        Action::OpenWindowsSetting,
    ] {
        let entry = Entry {
            name: "Project".into(),
            path: r"E:\Project".into(),
            breadcrumb: String::new(),
            action,
            branch: None,
            azure: None,
        };
        let history = History {
            entries: HashMap::from([(
                key_for(&entry).unwrap(),
                HistoryEntry {
                    count: 3,
                    last_used: 42,
                },
            )]),
            ..History::default()
        };
        let text = serde_json::to_string(&history).unwrap();
        let ranking = Ranking::from_history(serde_json::from_str(&text).unwrap());
        assert_eq!(
            ranking.rank_lower(&entry, r"e:\project"),
            (u64::MAX - 3, u64::MAX - 42)
        );
    }
}

#[test]
fn url_history_keeps_distinct_case_sensitive_targets() {
    let entry = |path: &str| Entry {
        name: "Page".into(),
        path: path.into(),
        breadcrumb: String::new(),
        action: Action::OpenUrl(path.into()),
        branch: None,
        azure: None,
    };
    let upper = entry("https://example.com/Repo?Key=A");
    let lower = entry("https://example.com/repo?Key=a");
    let history = History {
        entries: HashMap::from([
            (
                key_for(&upper).unwrap(),
                HistoryEntry {
                    count: 9,
                    last_used: 42,
                },
            ),
            (
                key_for(&lower).unwrap(),
                HistoryEntry {
                    count: 2,
                    last_used: 41,
                },
            ),
        ]),
        ..History::default()
    };
    let ranking = Ranking::from_history(history);
    assert_eq!(
        ranking.rank_lower(&upper, &upper.path.to_lowercase()),
        (u64::MAX - 9, u64::MAX - 42)
    );
    assert_eq!(
        ranking.rank_lower(&lower, &lower.path.to_lowercase()),
        (u64::MAX - 2, u64::MAX - 41)
    );
}

fn history_of(count: usize, now: u64) -> History {
    History {
        entries: (0..count)
            .map(|i| {
                (
                    format!("folder|e:/projects/group{}/project-{i}", i % 40),
                    HistoryEntry {
                        count: 1 + (i % 7) as u64,
                        last_used: now - (i as u64) * 3600,
                    },
                )
            })
            .collect(),
        ..History::default()
    }
}

#[test]
fn prune_drops_stale_entries_and_caps_the_count_oldest_first() {
    let now = 2 * MAX_AGE_SECS;
    let mut history = history_of(MAX_ENTRIES + 10, now);
    history.entries.insert(
        "folder|stale".into(),
        HistoryEntry {
            count: 99,
            last_used: now - MAX_AGE_SECS - 1,
        },
    );
    prune(&mut history, now);
    assert!(!history.entries.contains_key("folder|stale"));
    assert_eq!(history.entries.len(), MAX_ENTRIES);
    // history_of は i が大きいほど古い。最も新しい項目は残り、最も古い項目が落ちる
    assert!(
        history
            .entries
            .contains_key("folder|e:/projects/group0/project-0")
    );
    let oldest = MAX_ENTRIES + 9;
    let key = format!("folder|e:/projects/group{}/project-{oldest}", oldest % 40);
    assert!(!history.entries.contains_key(&key));
}

#[test]
fn prune_keeps_a_small_recent_history_untouched() {
    let now = 1_800_000_000;
    let mut history = history_of(50, now);
    prune(&mut history, now);
    assert_eq!(history.entries.len(), 50);
}

/// load / save のコストが件数にどう伸びるか。実ファイルには触れない。
#[test]
#[ignore = "手動計測用"]
fn bench_history_scaling() {
    use std::time::Instant;
    for count in [1_000usize, 10_000] {
        let history = history_of(count, 1_800_000_000);
        let pretty = serde_json::to_string_pretty(&history).unwrap();
        let compact = serde_json::to_string(&history).unwrap();
        let time = |body: &dyn Fn()| {
            body();
            let start = Instant::now();
            for _ in 0..50 {
                body();
            }
            start.elapsed().as_secs_f64() * 1000.0 / 50.0
        };
        let parse = time(&|| {
            std::hint::black_box(serde_json::from_str::<History>(&pretty).unwrap());
        });
        let ser_pretty = time(&|| {
            std::hint::black_box(serde_json::to_string_pretty(&history).unwrap());
        });
        let ser_compact = time(&|| {
            std::hint::black_box(serde_json::to_string(&history).unwrap());
        });
        println!(
            "{count:>6} 件: pretty {} B / compact {} B, parse {parse:.3} ms, \
             to_string_pretty {ser_pretty:.3} ms, to_string {ser_compact:.3} ms",
            pretty.len(),
            compact.len()
        );
    }
}

#[test]
fn load_from_strips_bom_and_defaults_missing_entries_field() {
    let root = std::env::temp_dir().join(format!(
        "waypoint-history-bom-{:x}",
        windows::core::GUID::new().unwrap().to_u128()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("history.json");
    std::fs::write(&path, "\u{feff}{}").unwrap();
    let loaded = load_from(&path).unwrap();
    assert!(loaded.entries.is_empty());
    assert!(loaded.query_picks.is_empty());

    std::fs::write(
        &path,
        "\u{feff}{\"entries\":{\"folder|c:\\\\a\":{\"count\":4,\"last_used\":9}}}",
    )
    .unwrap();
    let loaded = load_from(&path).unwrap();
    assert_eq!(loaded.entries["folder|c:\\a"].count, 4);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_history_is_not_overwritten_on_record() {
    let root = std::env::temp_dir().join(format!(
        "waypoint-history-corrupt-{:x}",
        windows::core::GUID::new().unwrap().to_u128()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("history.json");
    std::fs::write(&path, "{broken").unwrap();
    let recorder = HistoryRecorder::default();

    assert!(load_from(&path).is_err());
    recorder.record(r"folder|c:\project".into(), None, &path);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
    assert!(!path.with_extension("bak.json").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn count_selection_saturates_at_u64_max() {
    let mut records = HashMap::from([(
        "k".to_string(),
        HistoryEntry {
            count: u64::MAX,
            last_used: 1,
        },
    )]);
    count_selection(&mut records, "k".into(), 2);
    assert_eq!(records["k"].count, u64::MAX);
    assert_eq!(records["k"].last_used, 2);
}

#[test]
fn future_last_used_is_clamped_in_prune_and_ranking() {
    let now = 2 * MAX_AGE_SECS;
    let mut history = History::default();
    history.entries.insert(
        r"folder|c:\future".into(),
        HistoryEntry {
            count: 1,
            last_used: now + 999_999,
        },
    );
    for i in 0..MAX_ENTRIES {
        history.entries.insert(
            format!(r"folder|c:\item-{i}"),
            HistoryEntry {
                count: 1,
                last_used: now,
            },
        );
    }
    prune(&mut history, now);
    assert_eq!(history.entries.len(), MAX_ENTRIES);
    for record in history.entries.values() {
        assert!(record.last_used <= now);
    }

    let entry = Entry {
        name: "Future".into(),
        path: r"c:\future".into(),
        breadcrumb: String::new(),
        action: Action::OpenFolder(crate::config::OpenMode::Reuse),
        branch: None,
        azure: None,
    };
    let ranking = Ranking::from_history_at(
        History {
            entries: HashMap::from([(
                key_for(&entry).unwrap(),
                HistoryEntry {
                    count: 1,
                    last_used: now + 999_999,
                },
            )]),
            ..History::default()
        },
        now,
    );
    assert_eq!(
        ranking.rank_lower(&entry, &entry.path),
        (u64::MAX - 1, u64::MAX - now)
    );
}
