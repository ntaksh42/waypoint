//! 設定・動的候補・非同期に構築した索引を Quick Launch の状態へ反映する。
//!
//! いずれも UI スレッドから呼ぶ。索引の差し替えだけ `STATE` の借用内で行い、
//! 表示中なら借用を解放してから結果を描き直す。

use crate::config::Config;
use crate::dynamic::Menus;
use crate::quick_launch::Index;

use std::cell::RefCell;

use super::search::update_results;
use super::{MAX_LIST_RESULTS, STATE, State};

/// 索引をその場で構築して反映する (同期版)。
///
/// `Index::build` は実測 35〜91ms かかり、起動直後のコールドキャッシュでは
/// さらに伸びる。常駐中の UI スレッドからは呼ばず、`configure_settings` と
/// バックグラウンド構築 + `install_index` の組を使う (`tray::index_build`)。
/// 結果を待ってから終了する `--selftest` 用に残している。
pub fn configure(config: &Config, dynamic: &Menus) {
    configure_settings(config, dynamic);
    install_index(Index::build(config, dynamic), config, dynamic);
}

/// 設定値と config 由来の候補だけを即座に反映する。
///
/// apps / bookmarks / history / azure* はバックグラウンド構築が終わるまで
/// 手元の索引のもの (起動直後なら空) を使い続ける。登録済みフォルダは
/// この時点で検索できるので、構築待ちの間も Quick Launch は使える。
pub fn configure_settings(config: &Config, dynamic: &Menus) {
    STATE.with(|state| {
        let has_window = {
            let mut state = state.borrow_mut();
            state.index.refresh_config_items(config, dynamic);
            state.previous_query = None;
            state.visible_results = config
                .settings
                .quick_launch
                .visible_results
                .clamp(12, MAX_LIST_RESULTS);
            state.monitor = config.settings.quick_launch.monitor;
            state.workspaces_enabled = config.settings.quick_launch.include_editor_workspaces;
            state.everything_enabled = config.settings.quick_launch.include_everything;
            state.azure_devops = config.settings.quick_launch.azure_devops.clone();
            state.window.is_some()
        };
        if has_window {
            update_results(state);
        }
    });
}

/// バックグラウンドで構築した索引へ差し替える。
///
/// 構築に使った config はスレッドへ渡した時点の複製なので、その後の
/// お気に入り登録や存在しない項目の削除を取りこぼさないよう、config 由来の
/// 候補と Recent/Frequent は現在の値で組み直す (0.001ms 程度の軽量処理)。
pub fn install_index(mut index: Index, config: &Config, dynamic: &Menus) {
    STATE.with(|state| {
        let redraw = {
            let mut state = state.borrow_mut();
            index.refresh_config_items(config, dynamic);
            let tabs = state.browser_tabs.clone();
            index.set_browser_tabs(&tabs);
            // 構築中に F2 で別名を保存していたら、構築時に読んだ古い別名で上書きしない
            if state.index.aliases.is_newer_than(&index.aliases) {
                index.aliases = std::mem::take(&mut state.index.aliases);
            } else {
                index.aliases.live = std::mem::take(&mut state.index.aliases.live);
            }
            index.prune_live_aliases();
            if let Some(ranking) = crate::quick_launch_history::Ranking::latest() {
                index.ranking = ranking;
            }
            state.index = index;
            state.previous_query = None;
            // 構築完了までに始めた Live 検索は、そのまま結果を待つ。
            state.window.is_some() && !state.has_azure_live_results()
        };
        if redraw {
            update_results(state);
        }
    });
}

/// `configure` の軽量版。Recent/Frequent Folders と開いているウィンドウの
/// 一覧だけを差し替え、apps / bookmarks / history / azure* は保持する
/// (`Index::refresh_dynamic` 参照)。
///
/// `tray::actions::refresh_dynamic` (メニューを閉じるたびに呼ばれる) から
/// 使う。ここで `configure` と同じフル `Index::build` をやり直すと、
/// スタートメニューの COM 解決やブラウザ履歴の SQLite クエリまで
/// 道連れで再実行されて重い (実測)。
pub fn configure_dynamic(config: &Config, dynamic: &Menus) {
    STATE.with(|state| {
        let redraw = {
            let mut state = state.borrow_mut();
            // タブは `refresh_dynamic` で消えない。別経路 (`replace_browser_tabs`) で更新する
            state.index.refresh_dynamic(config, dynamic);
            state.index.prune_live_aliases();
            // Index の中身 (entries/windows) が変わったので、前回結果への
            // 絞り込み最適化 (`refined_search_term`) をそのまま使い回さない
            state.previous_query = None;
            state.window.is_some() && !state.has_azure_live_results()
        };
        if redraw {
            update_results(state);
        }
    });
}

/// `configure` の軽量版その 3。config 由来の候補だけを差し替え、
/// apps / bookmarks / history / azure* は保持する
/// (`Index::refresh_config_items` 参照)。
///
/// Quick Launch からのお気に入り登録 (`Ctrl+Shift+Enter`) から使う。
/// 項目が 1 件増えるだけの操作で、変わっていないスタートメニューの
/// 再スキャン (実測で数十 ms) を UI スレッドで走らせない。
///
/// 設定エディターからの保存 (`WM_RELOAD_CONFIG`) はこちらではなく
/// `configure_settings` + バックグラウンド構築を使う。Quick Launch の設定
/// (include_apps など) 自体が変わり得るので、全体を組み直す必要がある。
pub fn configure_config_items(config: &Config, dynamic: &Menus) {
    STATE.with(|state| {
        let redraw = {
            let mut state = state.borrow_mut();
            state.index.refresh_config_items(config, dynamic);
            // Index の中身 (entries) が変わったので、前回結果への絞り込み
            // 最適化 (`refined_search_term`) をそのまま使い回さない
            state.previous_query = None;
            state.window.is_some() && !state.has_azure_live_results()
        };
        if redraw {
            update_results(state);
        }
    });
}

/// `configure` の軽量版その 2。Azure DevOps の候補だけを差し替え、
/// apps / bookmarks / history / Recent/Frequent は保持する。
///
/// バックグラウンド同期の完了通知 (`WM_AZURE_DEVOPS_REFRESHED`) から使う。
/// SQLite の読み取りはバックグラウンドで完了済みなので、UI スレッドでは
/// メモリ上の候補を検索索引へ適用するだけにする。
pub(crate) fn configure_azure(config: &Config, built: crate::quick_launch::AzureBuilt) {
    STATE.with(|state| {
        let redraw = {
            let mut state = state.borrow_mut();
            if !state
                .index
                .install_azure(&config.settings.quick_launch, built)
            {
                return;
            }
            // Index の中身 (azure*) が変わったので、前回結果への絞り込み
            // 最適化 (`refined_search_term`) をそのまま使い回さない
            state.previous_query = None;
            // 描き直すとキャッシュ検索に戻るので、Live 検索の結果は残す
            state.window.is_some() && !state.has_azure_live_results()
        };
        if !redraw {
            return;
        }
        let edit = state.borrow().edit;
        let query = edit.map(super::input::read_text).unwrap_or_default();
        // Azure の候補が出ない検索モードは描き直さない
        if crate::quick_launch::prefix_badge(&query).is_none()
            || query.starts_with(crate::quick_launch::AZURE_DEVOPS_PREFIX)
        {
            super::alias_edit::refresh_keeping_selection(state);
        }
    });
}

/// Native Messaging host が届けた 1 接続分のタブ一覧を入れ替える。
///
/// タブの変更通知時だけ呼ばれる。Quick Launch が表示中なら、現在の通常検索と `t ` の結果も
/// 即座に差し替えるが、ブラウザへ同期問い合わせは行わない。
pub fn replace_browser_tabs(
    browser: crate::browser_tabs::Browser,
    source: Option<crate::window_instance::WindowInstance>,
    mut tabs: Vec<crate::browser_tabs::Tab>,
) {
    for tab in &mut tabs {
        tab.source = source;
    }
    STATE.with(|state| {
        let (has_window, edit, refresh_aliases) = {
            let mut state = state.borrow_mut();
            // 同じブラウザのプロファイル同士は別の host でつながる。
            let mut host_alive = std::collections::HashMap::new();
            let old_len = state.browser_tabs.len();
            state.browser_tabs.retain(|(owner, tab)| {
                tab.source.map_or(*owner != browser || source.is_none(), |host| {
                    *host_alive.entry(host).or_insert_with(|| host.is_current())
                })
            });
            // 拡張はタブの読み込み中など内容が変わらない通知でも全タブを送る。
            // 同じ一覧なら索引の再構築も再描画もしない
            let unchanged = {
                let mut current = state
                    .browser_tabs
                    .iter()
                    .filter(|(owner, tab)| *owner == browser && tab.source == source)
                    .map(|(_, tab)| tab);
                let mut incoming = tabs.iter();
                loop {
                    match (current.next(), incoming.next()) {
                        (None, None) => break true,
                        (Some(old), Some(new)) if old == new => {}
                        _ => break false,
                    }
                }
            };
            if unchanged && old_len == state.browser_tabs.len() {
                return;
            }
            state
                .browser_tabs
                .retain(|(owner, tab)| *owner != browser || tab.source != source);
            state
                .browser_tabs
                .extend(tabs.into_iter().map(|tab| (browser, tab)));
            let state = &mut *state;
            let searching_alias = state.previous_query.as_ref().is_some_and(|query| {
                state.index.aliases.live.matches_query(query)
            });
            let showing_tab_alias = state.results.iter().any(|entry| {
                matches!(&entry.action, crate::quick_launch::Action::FocusBrowserTab(target)
                    if target.focus_only && (target.source == source && target.browser == browser
                         || target.source.is_some_and(|host| host_alive.get(&host) == Some(&false))))
            });
            state.index.set_browser_tabs(&state.browser_tabs);
            let changed = state.index.prune_live_aliases();
            let refresh_aliases = showing_tab_alias || (searching_alias && changed);
            (state.window.is_some(), state.edit, refresh_aliases)
        };
        let query = edit.filter(|_| has_window).map(super::input::read_text);
        let in_tabs_mode = query.as_ref().is_some_and(|query| {
            query.starts_with(crate::quick_launch::TABS_PREFIX)
        });
        let in_normal_search = query.as_ref().is_some_and(|query| {
            !query.trim().is_empty()
                && crate::quick_launch::prefix_badge(query).is_none()
                && crate::quick_launch::normalize_path_input(query).is_none()
        });
        if in_tabs_mode {
            state.borrow_mut().previous_query = None;
            update_results(state);
        } else if in_normal_search || (has_window && refresh_aliases) {
            state.borrow_mut().previous_query = None;
            super::alias_edit::refresh_keeping_selection(state);
        }
    });
}

/// `t ` に入ったのにタブが 1 件も無ければ、host へ一覧の再送を頼む。
///
/// 常駐部の起動時にも頼んでいるが、host より先に常駐部が起動した・
/// 拡張を入れ直したなどで取りこぼした場合の保険。`PostMessage` だけで待たず、
/// ウィンドウを開いている間に 1 回までにする (打鍵ごとに窓を列挙しない)。
pub(super) fn request_tabs_if_empty(state: &RefCell<State>, query: &str) {
    if !query.starts_with(crate::quick_launch::TABS_PREFIX) {
        return;
    }
    {
        let mut state = state.borrow_mut();
        if state.tabs_resend_requested || !state.browser_tabs.is_empty() {
            return;
        }
        state.tabs_resend_requested = true;
    }
    crate::browser_tabs::request_resend();
}
