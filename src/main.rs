//! waypoint — ホットキーで呼び出す階層ポップアップランチャー。

// コンソールウィンドウを出さない
#![windows_subsystem = "windows"]

use waypoint::{autostart, panic_log, shell, single, startup_timing, tray, trigger};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};

fn main() {
    // GUI サブシステムでは panic の出力先が無い。最初に登録して
    // 以降の panic をログに残す
    panic_log::install();

    if std::env::args().any(|a| a == "--open-tab-setup-guide") {
        let _ = waypoint::browser_tabs::open_setup_guide();
        return;
    }

    // インストーラーが初回インストール時のみ渡す一度きりのフラグ。
    // 常駐は開始せず、自動起動 (FR-8.4) を有効にして即終了する。
    // トレイの手動トグルと同じ関数を呼ぶことで管理主体をアプリ側に一本化し、
    // MSI がレジストリキーを直接持つことによる二重管理を避ける (installer/waypoint.wxs 参照)。
    if std::env::args().any(|a| a == "--enable-autostart-once") {
        let _ = autostart::set_enabled(true);
        return;
    }

    // アンインストール時に現在のインストールが所有する自動起動・Native Messaging 登録だけを外す。
    if std::env::args().any(|a| a == "--cleanup-on-uninstall") {
        let _ = autostart::remove_if_owned();
        let _ = waypoint::browser_tabs::unregister_native_host();
        let _ = waypoint::bookmark_editor::unregister_native_host();
        return;
    }

    let selftest = std::env::args().any(|a| a == "--selftest");
    if std::env::args().any(|a| a == "--startup-timing") {
        startup_timing::enable();
        startup_timing::mark("diagnostic enabled");
    }
    // メニューの座標は物理ピクセルで扱うため、モニタごとの DPI を
    // 自前で解釈する。ウィンドウを作る前に宣言する必要がある。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // 二重起動なら既存プロセスにメニューを出させて終わる (FR-8.3)
    let _instance = match single::acquire() {
        Ok(guard) => guard,
        Err(single::AlreadyRunning) => {
            if !selftest {
                single::signal_existing();
            }
            return;
        }
    };

    // IShellWindows は STA を要求する (R-8)
    let _com = shell::ComGuard::new();

    // Native Messaging host はブラウザが起動する。ここでは Chrome / Edge が
    // host を見つけられるよう登録だけを済ませ、手作業を発生させない。
    let native_host_started = startup_timing::enabled().then(std::time::Instant::now);
    // お気に入り編集の host (FR-6.17) は Edge だけ。exe が無い開発環境では失敗するが、
    // タブ検索の登録とは独立なので結果は区別しない
    let native_host_result = waypoint::browser_tabs::register_native_host()
        .and(waypoint::bookmark_editor::register_native_host().or(Ok(())));
    if let Some(started) = native_host_started {
        startup_timing::mark_elapsed(
            if native_host_result.is_ok() {
                "Native Messaging host registered"
            } else {
                "Native Messaging host registration failed"
            },
            started.elapsed(),
        );
    }

    // トレイアイコンが見えてからホットキーが使えるまでの間に、ユーザーが
    // 触れる隙を作らない。先に受け口ウィンドウだけ作り (アイコンはまだ
    // 出ない)、設定読込とホットキー登録を終えてからアイコンを表示する。
    let tray_window_started = startup_timing::enabled().then(std::time::Instant::now);
    let hwnd = match tray::create_window() {
        Ok(hwnd) => hwnd,
        Err(err) => {
            if selftest {
                write_selftest_result(&format!("FAIL: tray install: {err}"));
            }
            return;
        }
    };
    if let Some(started) = tray_window_started {
        startup_timing::mark_elapsed("tray window created", started.elapsed());
    }

    // 結果を書いてすぐ終わる selftest だけは索引の完成を待つ。常駐時は
    // 構築をバックグラウンドへ回し、メッセージループを早く回し始める
    if selftest {
        tray::load_state_blocking();
    } else {
        tray::load_state(hwnd);
    }

    let quick_launch_hotkey = tray::register_quick_launch_hotkey_from_config(hwnd);
    tray::set_quick_launch_hotkey_failed(!quick_launch_hotkey.is_active());
    startup_timing::mark("Quick Launch hotkey registered");

    if !selftest && tray::show_icon(hwnd).is_err() {
        return;
    }
    if !selftest {
        startup_timing::mark("tray icon shown; entering message loop");
    }

    if selftest {
        write_selftest_result(&selftest_report(hwnd, quick_launch_hotkey));
        cleanup(hwnd);
        return;
    }

    // Azure DevOps の同期は索引の構築完了後に始まる (tray::index_build)
    tray::start_azure_full_refresh_timer(hwnd);
    tray::start_prune_timer(hwnd);
    tray::prefetch_menu_icons();

    // 再起動前から動いている host に、控えているタブ一覧を送り直させる
    // (拡張はタブが変わるまで送らないため、これが無いと `t ` が 0 件のまま)
    waypoint::browser_tabs::request_resend();

    run_message_loop();

    cleanup(hwnd);
}

fn cleanup(hwnd: HWND) {
    trigger::unregister_hotkeys(hwnd);
}

fn run_message_loop() {
    let mut msg = MSG::default();
    unsafe {
        // GetMessageW は終了時に 0、エラー時に -1 を返すため > 0 で抜ける
        while GetMessageW(&mut msg, Some(HWND::default()), 0, 0).0 > 0 {
            if !waypoint::quick_launch_window::handle_message(&msg) {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// GUI サブシステムのためコンソールに出力できない。
/// 常駐せずに結果をファイルへ書いて終了する自己診断モード。
fn selftest_report(hwnd: HWND, quick_launch_hotkey: trigger::Registration) -> String {
    let items = tray::item_count();
    let spec = tray::quick_launch_hotkey_spec();
    // ホットキーは native (RegisterHotKey) と hook (横取り) のどちらでも可
    let all_ok = quick_launch_hotkey.is_active();
    // 候補が出ないときに、どの取り込みが効いていないかを切り分ける。
    // GUI サブシステムで stdout が無く、不調の原因を追える経路がここしかない
    let counts = waypoint::quick_launch_window::index_counts()
        .into_iter()
        .map(|(name, count)| format!("{name}={count}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "{}: version={} window={:?} items={} quick_launch_hotkey=\"{}\":{} autostart={}\n\
         index: {}\n\
         everything={} log={}",
        if all_ok { "PASS" } else { "FAIL" },
        env!("CARGO_PKG_VERSION"),
        hwnd.0,
        items,
        spec,
        quick_launch_hotkey.label(),
        autostart::is_enabled(),
        counts,
        // Everything は未起動でも 0 件扱いで正常。起動有無だけ出す
        if waypoint::everything::is_running() {
            "running"
        } else {
            "not running"
        },
        waypoint::panic_log::log_path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "unavailable".to_string()),
    )
}

fn write_selftest_result(text: &str) {
    if let Ok(dir) = std::env::var("TEMP") {
        let _ = std::fs::write(format!("{dir}\\waypoint_selftest.txt"), text);
    }
}
