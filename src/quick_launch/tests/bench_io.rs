//! 索引構築とファイル / COM I/O のベンチ。
//!
//! 検索そのものではなく「表示や選択の前後で何が走るか」を測る。
//! 実運用のボトルネックは検索ではなくこちら側にあった
//! (`Index::build` 91ms / 35ms 対 軽量版 0.001ms、
//! 使用履歴の同期保存 18.8ms など)。
//!
//! 起動シーケンスとメニュー描画は `bench_startup` にある。

use super::super::*;
use super::bench_fixture::large_index;

/// 索引構築のうち、動的な差し替え (`refresh_dynamic`) で毎回走る部分。
/// Recent/Frequent Folders と開いているウィンドウが変わるたびに走る。
#[test]
#[ignore = "手動計測用"]
fn bench_index_rebuild() {
    use std::time::Instant;
    let index = large_index(2000, 3000, 5000, 500);

    let entries = index.entries.clone();
    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(super::super::search::LowerKeys::build_for(&entries));
    }
    println!(
        "LowerKeys::build_for({})  {:>7.3} ms",
        entries.len(),
        start.elapsed().as_secs_f64() * 1000.0 / 100.0
    );

    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(super::super::rank::bench_dedup(entries.clone()));
    }
    let dedup = start.elapsed().as_secs_f64() * 1000.0 / 100.0;
    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(entries.clone());
    }
    let clone_only = start.elapsed().as_secs_f64() * 1000.0 / 100.0;
    println!(
        "dedup_by_path({})         {:>7.3} ms  (clone {:.3} ms)",
        entries.len(),
        dedup - clone_only,
        clone_only
    );

    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(Ranking::default());
    }
    println!(
        "Ranking::default()        {:>7.3} ms",
        start.elapsed().as_secs_f64() * 1000.0 / 100.0
    );
}

/// スタートメニューの `.lnk` 列挙 (`a ` プレフィックスの母集団)。
/// `Index::build` で走る。実機のスタートメニューをそのまま読む。
///
/// コストのほぼ全部 (実測 30ms 中 27ms) が `.lnk` の実体解決で、
/// 内訳は `IPersistFile::Load` のファイル I/O。COM オブジェクトを
/// 1 個に使い回す・受け取りバッファを再利用するといった手は試したが
/// 速くならなかった (実測で差が出ず、複雑さだけ増えたので入れていない)。
/// `SLGP_RAWPATH` は環境変数が展開されず、正しいアプリまで壊れた
/// リンク扱いで落ちるので使えない (実測: 87 件 → 45 件)。
///
/// したがってここは「速くする」より「UI スレッドで何度も走らせない」
/// 方向で抑える (`Index::refresh_azure_candidates` / `refresh_dynamic` 参照)。
#[test]
#[ignore = "手動計測用"]
fn bench_apps_scan() {
    use std::time::Instant;
    // COM を使うので初期化しておく (常駐部は UI スレッドで初期化済み)。
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }
    let start = Instant::now();
    let apps = crate::apps::scan();
    let first = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let again = crate::apps::scan();
    let second = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "apps::scan() {} 件  1 回目 {first:>8.2} ms  2 回目 {second:>8.2} ms",
        apps.len()
    );
    assert_eq!(apps.len(), again.len());
}

/// フル `Index::build` の実測。実機のブックマーク・履歴・スタートメニューを
/// 読むので、起動時と設定リロード時のコストがそのまま出る。
///
/// この経路をユーザー操作のたびに通さないことが重要で、そのために
/// `refresh_dynamic` / `refresh_azure_candidates` / `refresh_config_items` がある。
#[test]
#[ignore = "手動計測用"]
fn bench_index_build_full() {
    use crate::config::Config;
    use crate::dynamic::Menus;
    use std::time::Instant;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }
    let config = Config::default();
    let dynamic = Menus::default();

    let start = Instant::now();
    let index = Index::build(&config, &dynamic);
    let cold = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let warm_index = Index::build(&config, &dynamic);
    let warm = start.elapsed().as_secs_f64() * 1000.0;

    println!(
        "Index::build 1 回目 {cold:>8.2} ms  2 回目 {warm:>8.2} ms  (entries={} bookmarks={} history={} apps={})",
        index.entries.len(),
        index.bookmarks.len(),
        index.history.len(),
        index.apps.len(),
    );

    // 軽量版との比較
    let mut index = warm_index;
    let start = Instant::now();
    index.refresh_dynamic(&config, &dynamic);
    let dynamic_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    index.refresh_config_items(&config, &dynamic);
    let config_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("refresh_dynamic {dynamic_ms:>8.3} ms  refresh_config_items {config_ms:>8.3} ms");
}

/// Azure 同期完了通知のバックグラウンド読取と UI スレッド上の適用を分けて実測する。
#[test]
#[ignore = "手動計測用"]
fn bench_azure_refresh() {
    use std::time::Instant;

    let config = match crate::config::load() {
        crate::config::LoadOutcome::Loaded(config)
        | crate::config::LoadOutcome::Created(config) => config,
        crate::config::LoadOutcome::Failed(error) => {
            println!("(実機の config を読めないので skip: {error})");
            return;
        }
    };
    let dynamic = crate::dynamic::Menus::default();
    let mut index = Index::build(&config, &dynamic);
    let azure_settings = &config.settings.quick_launch.azure_devops;

    let start = Instant::now();
    crate::azure_devops::prune_cache(azure_settings)
        .expect("Azure candidate cache must be writable for this machine benchmark");
    let prune_ms = start.elapsed().as_secs_f64() * 1000.0;

    let start = Instant::now();
    let groups = crate::azure_devops::try_cached_candidate_groups(azure_settings)
        .expect("Azure candidate cache must be readable for this machine benchmark");
    let cache_read = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    for _ in 0..100 {
        index.refresh_azure_candidates(
            &config.settings.quick_launch,
            std::hint::black_box(groups.clone()),
        );
    }
    let apply_ms = start.elapsed().as_secs_f64() * 1000.0 / 100.0;

    println!(
        "azure background prune {prune_ms:>8.3} ms  cache read {cache_read:>8.3} ms  UI snapshot apply {apply_ms:>8.3} ms  (PR/Project={} work_items={})",
        index.azure.len(),
        index.azure_work_items.len(),
    );
    assert!(
        apply_ms < 50.0,
        "UI snapshot apply exceeded 50 ms: {apply_ms:.3} ms"
    );
}

/// 1 行描くたびに走る `Entry` の複製。`draw_list_item` は借用を解放してから
/// 描くために結果を clone しており、再描画のたびに行数ぶん走る
/// (`LBS_OWNERDRAWVARIABLE` なので打鍵ごとの `LB_RESETCONTENT` で全行再描画)。
///
/// 結論: 再描画 1 回ぶんで 0.0016ms しかかからないので手を入れない。
/// この clone は再入 (`RefCell` の借用を解放してから描く) のために
/// あるので、消すと `quick_launch_reentrancy_test` が守っている性質を
/// 壊す。コストが無視できる以上、触る理由がない。
#[test]
#[ignore = "手動計測用"]
fn bench_row_entry_clone() {
    use std::time::Instant;
    const VISIBLE_ROWS: usize = 24;
    let index = large_index(2000, 3000, 5000, 500);
    let results: Vec<Entry> = index
        .search("project")
        .into_iter()
        .take(VISIBLE_ROWS)
        .cloned()
        .collect();

    let start = Instant::now();
    for _ in 0..2000 {
        // 1 回の再描画ぶん (可視行すべて)
        for entry in &results {
            std::hint::black_box(entry.clone());
        }
    }
    println!(
        "Entry::clone x{VISIBLE_ROWS} (再描画 1 回ぶん) {:>8.4} ms",
        start.elapsed().as_secs_f64() * 1000.0 / 2000.0
    );
}

/// アイコンのキャッシュ参照キー。`bitmap_for_sized` 等が呼び出しごとに
/// `format!` でキーを作るため、再描画のたびに行数ぶんの確保とハッシュが走る。
///
/// 結論: 再描画 1 回ぶん (24 行) で 0.003ms。確保を使い回しても 0.001ms に
/// なるだけで、キーの組み立てを呼び出し側へ引き回す複雑さに見合わない。
/// 手を入れない判断の根拠として計測値だけ残す。
#[test]
#[ignore = "手動計測用"]
fn bench_icon_cache_key() {
    use std::collections::HashMap;
    use std::time::Instant;
    const VISIBLE_ROWS: usize = 24;
    let paths: Vec<String> = (0..VISIBLE_ROWS)
        .map(|i| format!(r"E:\projects\group{}\project-{i}\src", i % 8))
        .collect();
    let mut cache: HashMap<String, isize> = HashMap::new();
    for (i, path) in paths.iter().enumerate() {
        cache.insert(format!("{}:{path}", 32), i as isize);
    }

    // 現行: format! でキーを作って引く
    let start = Instant::now();
    for _ in 0..2000 {
        let mut found = 0;
        for path in &paths {
            let key = format!("{}:{path}", 32);
            if cache.contains_key(&key) {
                found += 1;
            }
        }
        std::hint::black_box(found);
    }
    let with_format = start.elapsed().as_secs_f64() * 1000.0 / 2000.0;

    // 比較: 確保を使い回した場合 (1 本の String をクリアして詰め直す)
    let start = Instant::now();
    let mut key = String::new();
    for _ in 0..2000 {
        let mut found = 0;
        for path in &paths {
            key.clear();
            key.push_str("32:");
            key.push_str(path);
            if cache.contains_key(key.as_str()) {
                found += 1;
            }
        }
        std::hint::black_box(found);
    }
    let reused = start.elapsed().as_secs_f64() * 1000.0 / 2000.0;

    println!(
        "icon cache key x{VISIBLE_ROWS}: format! {with_format:>8.5} ms  /  確保使い回し {reused:>8.5} ms"
    );
}

/// Recent/Frequent Folders と開いているウィンドウの列挙 (`dynamic::refresh`)。
/// メニューを閉じるたびにバックグラウンドスレッドで走る。UI は塞がないが、
/// 遅すぎると次回表示までに結果が間に合わない。
///
/// 内訳 (実測、Recent 33 件): `scan_recent_items` が 27.6ms でほぼ全部。
/// `apps::scan` と同じく `.lnk` の COM 実体解決が理由。履歴の読み書きは
/// 0.05ms、`enumerate_windows` は 0.15ms、`frequent_entries` は 0.35ms で
/// いずれも誤差。
///
/// `refresh_async` が再入ガード付きでバックグラウンドに逃がし、UI 側は
/// 軽量な `configure_dynamic` しか通らないので、この 44ms は表示経路には
/// 乗らない。手を入れる対象ではない。
#[test]
#[ignore = "手動計測用"]
fn bench_dynamic_refresh() {
    use std::time::Instant;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
    }
    let menus = crate::dynamic::refresh(); // ウォームアップ
    let start = Instant::now();
    let menus2 = crate::dynamic::refresh();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "dynamic::refresh {ms:>8.2} ms  (recent={} frequent={} windows={})",
        menus2.recent_folders.len(),
        menus2.frequent_folders.len(),
        menus2.all_windows.len(),
    );
    assert_eq!(menus.all_windows.len(), menus2.all_windows.len());
}

/// 候補を選んだ直後に走る使用履歴の記録 (`quick_launch_history::record`)。
///
/// `WM_QUICK_LAUNCH_EXECUTE` の中で、実際にフォルダやアプリを開く**前**に
/// 同期で呼ばれる。JSON 全体の読み込み → 更新 → 原子的保存 (temp→replace) を
/// 行うため、ここが遅いとユーザーの体感 (選んでから開くまで) に直接乗る。
#[test]
#[ignore = "手動計測用"]
fn bench_history_record() {
    use std::time::Instant;
    let entry = Entry {
        azure: None,
        name: "Waypoint".into(),
        breadcrumb: "Projects".into(),
        path: r"E:\waypoint".into(),
        action: Action::OpenFolder(crate::config::OpenMode::NewWindow),
        branch: None,
    };
    // 実機の履歴ファイルをそのまま使う (件数がコストに効く)
    for _ in 0..3 {
        crate::quick_launch_history::record_blocking(&entry);
    }
    let start = Instant::now();
    for _ in 0..20 {
        crate::quick_launch_history::record_blocking(&entry);
    }
    println!(
        "quick_launch_history::record {:>8.3} ms/回 (選択のたびに UI スレッドで同期実行)",
        start.elapsed().as_secs_f64() * 1000.0 / 20.0
    );
}

/// `record` の内訳。load / update / save のどこに 15ms が乗っているか。
#[test]
#[ignore = "手動計測用"]
fn bench_history_record_breakdown() {
    use crate::quick_launch_history::bench_parts;
    use std::time::Instant;

    let entry = Entry {
        azure: None,
        name: "Waypoint".into(),
        breadcrumb: "Projects".into(),
        path: r"E:\waypoint".into(),
        action: Action::OpenFolder(crate::config::OpenMode::NewWindow),
        branch: None,
    };
    macro_rules! part {
        ($label:expr, $body:expr) => {{
            for _ in 0..3 {
                std::hint::black_box($body);
            }
            let start = Instant::now();
            for _ in 0..20 {
                std::hint::black_box($body);
            }
            println!(
                "{:<26} {:>8.3} ms",
                $label,
                start.elapsed().as_secs_f64() * 1000.0 / 20.0
            );
        }};
    }
    part!("load (JSON 読み込み)", bench_parts::load_len());
    part!("save (原子的保存)", bench_parts::save_roundtrip());
    part!("record 全体", {
        crate::quick_launch_history::record_blocking(&entry);
        0
    });
}

/// `record_async` がバックグラウンドスレッドでも確実に書き込むかの確認。
/// 実機の履歴ファイルを更新するので、ベンチ扱い (`#[ignore]`) にしてある。
#[test]
#[ignore = "実機の履歴を更新するため手動実行"]
fn bench_record_async_persists() {
    use std::time::Instant;
    let entry = Entry {
        azure: None,
        name: "Waypoint".into(),
        breadcrumb: "Projects".into(),
        path: r"E:\waypoint".into(),
        action: Action::OpenFolder(crate::config::OpenMode::NewWindow),
        branch: None,
    };
    // 呼び出し側が待たされないことを見る (スレッド生成のみ)
    let start = Instant::now();
    crate::quick_launch_history::record_async(&entry, None);
    let call = start.elapsed().as_secs_f64() * 1000.0;
    println!("record_async の呼び出し側 {call:>8.4} ms (書き込みは待たない)");

    // 書き込み完了を待ってから結果を確認する
    std::thread::sleep(std::time::Duration::from_millis(500));
    let ranking = crate::quick_launch_history::Ranking::load();
    let (count_rank, _) = ranking.rank_lower(&entry, &entry.path.to_lowercase());
    assert_ne!(
        count_rank,
        u64::MAX,
        "record_async の書き込みが履歴に反映されていない"
    );
    println!("書き込み後の count = {}", u64::MAX - count_rank);
}

/// お気に入り登録 (`Ctrl+Shift+Enter`) で走る設定ファイルの保存。
/// `config::save` も `write_atomic` 経由なのでディスク flush を伴う。
///
/// 実測 6.08ms。`quick_launch_history::record` (18.8ms) と同じ形だが、
/// **こちらは非同期にしない。** 履歴は次回以降の並び順にしか効かない
/// カウンタなので落としても実害が無いのに対し、config はユーザーが今
/// 追加した項目そのもの。書き終わる前にプロセスが落ちれば「登録したのに
/// 消えた」になる。頻度も「選択のたび」ではなく明示操作のときだけなので、
/// 6ms を同期で払う方が妥当。
#[test]
#[ignore = "手動計測用"]
fn bench_config_save() {
    use std::time::Instant;
    let config = match crate::config::load() {
        crate::config::LoadOutcome::Loaded(config)
        | crate::config::LoadOutcome::Created(config) => config,
        crate::config::LoadOutcome::Failed(_) => return,
    };
    // 読み込んだものをそのまま保存し直す (内容は変えない)
    let _ = crate::config::save(&config);
    let start = Instant::now();
    for _ in 0..20 {
        let _ = crate::config::save(&config);
    }
    println!(
        "config::save {:>8.3} ms/回 (お気に入り登録のたびに UI スレッドで同期実行)",
        start.elapsed().as_secs_f64() * 1000.0 / 20.0
    );
}

/// 1 行描くたびに走るハイライト範囲の計算 (`draw_list_item` → `highlight_ranges`)。
/// 24 行ぶん = 再描画 1 回ぶん。
#[test]
#[ignore = "手動計測用"]
fn bench_highlight_ranges() {
    use std::time::Instant;
    const VISIBLE_ROWS: usize = 24;
    let index = large_index(2000, 3000, 5000, 500);
    for term in ["project", "prj 4", "zzz"] {
        let results: Vec<Entry> = index
            .search("project")
            .into_iter()
            .take(VISIBLE_ROWS)
            .cloned()
            .collect();
        let start = Instant::now();
        for _ in 0..2000 {
            for entry in &results {
                std::hint::black_box(super::super::highlight_ranges(&entry.name, term));
            }
        }
        println!(
            "highlight_ranges x{VISIBLE_ROWS} {term:<8} (再描画 1 回ぶん) {:>8.4} ms",
            start.elapsed().as_secs_f64() * 1000.0 / 2000.0
        );
    }
}

/// `Index::build` の取り込みのうちブックマーク・閲覧履歴の読み取り (実機データ)。
/// 1 回目は読み込み、2 回目以降は更新日時が同じなので記憶した結果を使う。
#[test]
#[ignore = "手動計測用"]
fn bench_browser_scans() {
    use std::time::Instant;
    let time = |label: &str, run: &dyn Fn() -> usize| {
        let start = Instant::now();
        let count = run();
        let cold = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(run());
        }
        let warm = start.elapsed().as_secs_f64() * 1000.0 / 50.0;
        println!("{label:<18} 1 回目 {cold:>8.3} ms  2 回目以降 {warm:>8.3} ms  ({count} 件)");
    };
    time("bookmarks::scan", &|| crate::bookmarks::scan().len());
    time("browser_history::scan", &|| {
        crate::browser_history::scan().len()
    });
}

/// Azure 同期完了時に UI スレッドで走る候補 → `Entry` / `LowerKeys` 変換
/// (`refresh_azure_candidates`)。PR 3000 件 + Work Item 800 件の合成データ。
#[test]
#[ignore = "手動計測用"]
fn bench_azure_refresh_synthetic() {
    use crate::azure_devops::{CachedCandidateGroups, Candidate, Kind};
    use std::time::Instant;
    let candidate = |kind: Kind, i: usize| Candidate {
        kind,
        status: "active".into(),
        name: format!(
            "PR {}: Fix the flaky integration test number {i}",
            10000 + i
        ),
        detail: "Azure DevOps — org / project / repo".into(),
        branch: Some(format!("feature/topic-{i}")),
        url: format!(
            "https://dev.azure.com/org/project/_git/repo/pullrequest/{}",
            10000 + i
        ),
        organization: "org".into(),
        project: "project".into(),
        aliases: Vec::new(),
        priority: 0,
        is_mine: i.is_multiple_of(5),
        is_author: i.is_multiple_of(5),
        is_reviewer: i.is_multiple_of(7),
        needs_my_review: false,
        waiting_for_others: false,
        is_draft: false,
        ready_to_complete: false,
        is_stale: false,
        work_item_type: (kind == Kind::WorkItem).then(|| "Bug".to_string()),
    };
    let groups = CachedCandidateGroups {
        pull_requests: (0..3000).map(|i| candidate(Kind::PullRequest, i)).collect(),
        work_items: (0..800).map(|i| candidate(Kind::WorkItem, i)).collect(),
    };
    let config = crate::config::Config::default();
    let mut index = Index::build(&config, &crate::dynamic::Menus::default());
    let settings = &config.settings.quick_launch;
    // 背景スレッドで走る変換 (build_azure) と、UI スレッドで走る差し替え (install_azure)
    let start = Instant::now();
    let mut builts = Vec::new();
    for _ in 0..20 {
        builts.push(super::super::build_azure(
            &settings.azure_devops,
            std::hint::black_box(groups.clone()),
        ));
    }
    let background = start.elapsed().as_secs_f64() * 1000.0 / 20.0;
    let start = Instant::now();
    for built in builts {
        index.install_azure(settings, built);
    }
    let ui = start.elapsed().as_secs_f64() * 1000.0 / 20.0;
    println!(
        "Azure 同期完了 (PR 3000 + WI 800): 背景 build_azure(clone 込み) {background:>8.3} ms  UI install_azure {ui:>8.3} ms"
    );
}
