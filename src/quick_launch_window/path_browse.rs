//! パス入力・フォルダ候補での Tab 操作 (FR-9.24〜FR-9.26)。
//!
//! 列挙 (`read_dir`) は I/O で、切断済みドライブや不達の UNC は SMB のタイムアウトまで
//! 返らない。UI スレッドでは呼ばず、Tab の明示操作のときだけ別スレッドで行い、
//! `WM_QUICK_LAUNCH_PATH_LIST` で結果を受け取る。打鍵では列挙しない (FR-9.4)。

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_SYSTEM};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SendMessageW, SetWindowTextW};
use windows::core::HSTRING;

use super::input::{current_selection, entry_at_row, read_text};
use super::search::update_results;
use super::{STATE, State, WM_QUICK_LAUNCH_PATH_LIST};
use crate::config::OpenMode;
use crate::quick_launch::{
    Action, Entry, common_prefix, dir_entry, dirs_matching, normalize_path_input, parent_path,
    prefix_badge, same_dir, split_dir_prefix,
};

/// 一覧表示と巡回に使う最大件数。補完の照合では全件を使う。
const MAX_VISIBLE_DIRS: usize = 200;
/// 列挙済みのディレクトリ一覧 (`dir` は末尾 `\` 付き)。同じ親の間は使い回す。
pub(in crate::quick_launch_window) struct PathList {
    pub dir: String,
    pub names: Vec<String>,
}

/// Tab で候補を巡回している最中の状態。`text` は直近に検索欄へ書いたパスで、
/// 入力がそれと一致する間だけ巡回が続いているとみなす。
pub(in crate::quick_launch_window) struct PathCycle {
    pub dir: String,
    pub matches: Vec<String>,
    pub index: Option<usize>,
    pub text: String,
}

/// 最新の列挙要求の ID。古いスレッドは結果を残さず捨てる。
static LATEST_ID: AtomicU32 = AtomicU32::new(0);
type PathReply = (u32, String, Vec<String>);
static REPLY: Mutex<Option<PathReply>> = Mutex::new(None);

/// 入力がパスでなくなったら閲覧状態を捨て、巡回中でなくなっていれば巡回だけ捨てる。
pub(super) fn sync(state: &RefCell<State>, query: &str) {
    let mut state = state.borrow_mut();
    match normalize_path_input(query) {
        None => {
            state.path_browse = false;
            state.path_cycle = None;
            state.path_tab_pending = None;
        }
        Some(path) => {
            if state.path_cycle.as_ref().is_some_and(|c| c.text != path) {
                state.path_cycle = None;
            }
        }
    }
}

/// ウィンドウを開くたびに列挙結果を捨てる (フォルダの中身は変わりうる)。
pub(super) fn reset(state: &mut State) {
    state.path_list = None;
    state.path_list_requested = None;
    state.path_browse = false;
    state.path_cycle = None;
    state.path_tab_pending = None;
}

/// パス入力時の候補を組み立てる。`results` には通常検索の結果が入っている。
///
/// 閲覧中・巡回中は検索結果の代わりに列挙したサブディレクトリを並べ、そうでなければ
/// 確定候補 (FR-9.24) を先頭に足すだけ。戻り値は選択すべき行 (巡回中のみ)。
pub(super) fn apply_results(state: &mut State, entry: Entry) -> Option<usize> {
    let path = normalize_path_input(&entry.path)?;
    let (dir, prefix) = split_dir_prefix(&path);
    let mut select = None;
    let listing: Option<Vec<String>> = if let Some(cycle) = &state.path_cycle {
        select = cycle.index.map(|i| i + 1);
        Some(cycle.matches.clone())
    } else if state.path_browse
        && let Some(list) = state.path_list.as_ref().filter(|l| same_dir(&l.dir, dir))
    {
        Some(
            dirs_matching(&list.names, prefix)
                .into_iter()
                .take(MAX_VISIBLE_DIRS)
                .cloned()
                .collect(),
        )
    } else {
        None
    };
    state.highlight_term.clear();
    match listing {
        Some(names) => {
            if names.is_empty() {
                state.empty_message = Some("No subfolders".to_string());
            }
            let dir = if let Some(cycle) = &state.path_cycle {
                cycle.dir.clone()
            } else {
                dir.to_string()
            };
            state.results = std::iter::once(entry)
                .chain(names.iter().map(|name| dir_entry(&dir, name)))
                .collect();
        }
        None => state.results.insert(0, entry),
    }
    select
}

/// 閲覧中で、入力のディレクトリがまだ列挙されていなければ別スレッドで列挙を始める。
pub(super) fn ensure_list(state: &RefCell<State>, query: &str) {
    let Some(path) = normalize_path_input(query) else {
        return;
    };
    let (dir, _) = split_dir_prefix(&path);
    let (window, id) = {
        let mut state = state.borrow_mut();
        if !state.path_browse
            || state
                .path_list
                .as_ref()
                .is_some_and(|l| same_dir(&l.dir, dir))
            || state
                .path_list_requested
                .as_deref()
                .is_some_and(|d| same_dir(d, dir))
        {
            return;
        }
        state.path_list_reply_id = state.path_list_reply_id.wrapping_add(1);
        state.path_list_requested = Some(dir.to_string());
        (state.window, state.path_list_reply_id)
    };
    let Some(window) = window else {
        return;
    };
    LATEST_ID.store(id, Ordering::SeqCst);
    let notify = window.0 as isize;
    let dir = dir.to_string();
    std::thread::spawn(move || {
        let names = list_dirs(&dir);
        {
            let Ok(mut slot) = REPLY.lock() else {
                return;
            };
            if LATEST_ID.load(Ordering::SeqCst) != id {
                return;
            }
            *slot = Some((id, dir, names));
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(notify as *mut _)),
                WM_QUICK_LAUNCH_PATH_LIST,
                WPARAM(id as usize),
                LPARAM(0),
            );
        }
    });
}

/// 直下のサブディレクトリ名を並べ替えて返す。読めなければ空。
fn list_dirs(dir: &str) -> Vec<String> {
    use std::os::windows::fs::MetadataExt;
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        // `DirEntry::metadata` は列挙で得た情報で、追加の stat を伴わない
        .filter(|e| {
            e.metadata().is_ok_and(|metadata| {
                // ディレクトリへのシンボリックリンクにも DIRECTORY 属性は付く。
                // $Recycle.Bin や互換用ジャンクションは SYSTEM 属性で除く。
                let attributes = metadata.file_attributes();
                attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
                    && attributes & FILE_ATTRIBUTE_SYSTEM.0 == 0
            })
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// 列挙スレッドからの通知。古い要求の応答は捨てる。
pub(super) fn handle_list_reply(id: u32) {
    if let Some(reply) = take_reply(&REPLY, id) {
        apply_list_reply(reply);
    }
}

fn apply_list_reply((id, dir, names): PathReply) {
    let path = STATE
        .with(|state| state.borrow().edit)
        .map(read_text)
        .and_then(|query| normalize_path_input(&query));
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if id != state.path_list_reply_id {
            return None;
        }
        state.path_list_requested = None;
        let pending = state.path_tab_pending.take();
        // 列挙中に検索モードや親フォルダが変わったら、現在の候補に触れない。
        if !state.path_browse
            || !path
                .as_deref()
                .is_some_and(|path| same_dir(split_dir_prefix(path).0, &dir))
        {
            return None;
        }
        state.path_list = Some(PathList { dir, names });
        Some(pending)
    });
    let Some(pending) = pending else {
        return;
    };
    // Tab を待たせていた入力がそのままなら補完を続け、変わっていたら一覧だけ更新する
    if pending.is_some() && pending == path {
        tab(false);
    } else {
        STATE.with(update_results);
    }
}

fn take_reply(slot: &Mutex<Option<PathReply>>, id: u32) -> Option<PathReply> {
    slot.lock().ok()?.take_if(|(reply_id, ..)| *reply_id == id)
}

/// `Tab` / `Shift+Tab`。常に押下を消費する (他のキー処理へ流さない)。
pub(super) fn on_tab() {
    tab(unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0);
}

pub(super) fn should_refresh_after_tab(planned: Option<&str>, shift: bool, pending: bool) -> bool {
    planned.is_none() && !shift && !pending
}

pub(super) fn tab(shift: bool) {
    let Some(edit) = STATE.with(|state| state.borrow().edit) else {
        return;
    };
    let query = read_text(edit);
    if let Some(path) = normalize_path_input(&query) {
        let (text, needs_refresh) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let text = plan_path_tab(&mut state, &path, shift);
            let needs_refresh =
                should_refresh_after_tab(text.as_deref(), shift, state.path_tab_pending.is_some());
            (text, needs_refresh)
        });
        match text {
            Some(text) if text != query => set_query(edit, &text),
            // 文字列は変わらないが一覧は作り直す (巡回の開始・一覧表示)
            Some(_) => STATE.with(update_results),
            // 列挙済みで 0 件だったときも "No subfolders" を表示させる (#251)
            None if needs_refresh => STATE.with(update_results),
            None => {}
        }
        STATE.with(|state| ensure_list(state, &read_text(edit)));
    } else if !shift {
        descend_into_selected(edit, &query);
    }
}

/// パス入力中の Tab。検索欄に書き込む新しい文字列を返す (不要なら `None`)。
pub(super) fn plan_path_tab(state: &mut State, path: &str, shift: bool) -> Option<String> {
    if let Some(cycle) = state.path_cycle.as_mut().filter(|c| c.text == path) {
        let len = cycle.matches.len();
        let index = match (cycle.index, shift) {
            (None, false) => 0,
            (None, true) => len - 1,
            (Some(i), false) => (i + 1) % len,
            (Some(i), true) => (i + len - 1) % len,
        };
        cycle.index = Some(index);
        cycle.text = format!("{}{}", cycle.dir, cycle.matches[index]);
        return Some(cycle.text.clone());
    }
    state.path_cycle = None;
    state.path_browse = true;
    if shift {
        // 巡回中でなければ 1 階層上へ戻る。ルートでは何もしない
        return parent_path(path);
    }
    let (dir, prefix) = split_dir_prefix(path);
    let Some(list) = state.path_list.as_ref().filter(|l| same_dir(&l.dir, dir)) else {
        // 列挙が届いたらこの入力へ Tab を適用する
        state.path_tab_pending = Some(path.to_string());
        return None;
    };
    let hits = dirs_matching(&list.names, prefix);
    match hits.len() {
        0 => None,
        1 => Some(format!("{dir}{}\\", hits[0])),
        _ => {
            let common = common_prefix(&hits);
            let matches: Vec<String> = hits.into_iter().take(MAX_VISIBLE_DIRS).cloned().collect();
            let (index, text) = if prefix.is_empty() {
                // 末尾 `\` の Tab は直下の一覧を出すだけ
                (None, path.to_string())
            } else if common.chars().count() > prefix.chars().count() {
                (None, format!("{dir}{common}"))
            } else {
                (Some(0), format!("{dir}{}", matches[0]))
            };
            state.path_cycle = Some(PathCycle {
                dir: dir.to_string(),
                matches,
                index,
                text: text.clone(),
            });
            Some(text)
        }
    }
}

/// 選択中のフォルダ候補の配下へ潜る (FR-9.26)。対象は実パスの `OpenFolder` だけで、
/// プレフィックスモード (`ps ` 等) では検索欄の置換でモードが外れるため何もしない。
fn descend_into_selected(edit: HWND, query: &str) {
    if prefix_badge(query).is_some() {
        return;
    }
    let target = STATE.with(|state| {
        let state = state.borrow();
        let entry = current_selection(state.list).and_then(|row| entry_at_row(&state, row))?;
        matches!(
            entry.action,
            Action::OpenFolder(OpenMode::NewWindow | OpenMode::Reuse)
        )
        .then_some(entry.path)
    });
    let Some(path) = target.and_then(|p| normalize_path_input(&p)) else {
        return;
    };
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.path_browse = true;
        state.path_cycle = None;
    });
    set_query(edit, &format!("{}\\", path.trim_end_matches('\\')));
}

/// 検索欄を置き換えてカーソルを末尾へ置く。`SetWindowTextW` は同期で
/// `EN_CHANGE` を送るので `update_results` が走る。STATE の借用外で呼ぶこと。
fn set_query(edit: HWND, text: &str) {
    let cursor = text.encode_utf16().count();
    unsafe {
        let _ = SetWindowTextW(edit, &HSTRING::from(text));
        let _ = SetFocus(Some(edit));
        let _ = SendMessageW(
            edit,
            EM_SETSEL,
            Some(WPARAM(cursor)),
            Some(LPARAM(cursor as isize)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_listing_cannot_replace_results_after_switching_to_azure_search() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
        use windows::core::w;

        let edit = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!("az wit bug"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        STATE.with(|state| {
            *state.borrow_mut() = State {
                edit: Some(edit),
                azure_live_shown: true,
                azure_work_item_reply_id: 25,
                path_list_requested: Some(r"C:\slow\".into()),
                path_list_reply_id: 7,
                ..State::default()
            };
        });

        apply_list_reply((7, r"C:\slow\".into(), vec!["Test folder".into()]));

        let observed = STATE.with(|state| {
            let state = state.replace(State::default());
            (
                state.azure_live_shown,
                state.azure_work_item_reply_id,
                state.path_list_requested,
            )
        });
        unsafe { DestroyWindow(edit).unwrap() };
        assert_eq!(observed, (true, 25, None));
    }

    #[test]
    fn an_old_notification_cannot_discard_a_newer_path_listing() {
        let reply = (2, r"C:\new\".to_string(), vec!["folder".to_string()]);
        let slot = Mutex::new(Some(reply.clone()));

        assert_eq!(take_reply(&slot, 1), None);
        assert_eq!(take_reply(&slot, 2), Some(reply));
    }

    #[test]
    fn tab_lists_directory_symlinks_but_skips_file_symlinks() {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        use windows::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;

        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-path-symlinks-{id:x}"));
        let target = root.join("target");
        let directory_link = root.join("link");
        std::fs::create_dir_all(&target).unwrap();
        if let Err(error) = symlink_dir(&target, &directory_link) {
            std::fs::remove_dir(&target).unwrap();
            std::fs::remove_dir(&root).unwrap();
            // 開発者モードも管理者権限も無い Windows ではリンクを作成できない。
            assert_eq!(
                error.raw_os_error(),
                Some(ERROR_PRIVILEGE_NOT_HELD.0 as i32)
            );
            return;
        }
        let file = root.join("file");
        let file_link = root.join("file-link");
        std::fs::write(&file, []).unwrap();
        symlink_file(&file, &file_link).unwrap();

        let names = list_dirs(root.to_str().unwrap());
        std::fs::remove_file(&file_link).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&directory_link).unwrap();
        std::fs::remove_dir(&target).unwrap();
        std::fs::remove_dir(&root).unwrap();
        assert_eq!(names, ["link", "target"]);
    }

    #[test]
    fn tab_can_complete_a_directory_beyond_the_display_limit() {
        let id = windows::core::GUID::new().unwrap().to_u128();
        let root = std::env::temp_dir().join(format!("waypoint-path-list-{id:x}"));
        std::fs::create_dir_all(&root).unwrap();
        for index in 0..MAX_VISIBLE_DIRS {
            std::fs::create_dir(root.join(format!("folder{index:03}"))).unwrap();
        }
        std::fs::create_dir(root.join("zebra")).unwrap();
        let directory = format!("{}\\", root.display());
        let mut state = State {
            path_list: Some(PathList {
                dir: directory.clone(),
                names: list_dirs(&directory),
            }),
            ..State::default()
        };
        let completed = plan_path_tab(&mut state, &format!("{directory}zeb"), false);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(completed, Some(format!("{directory}zebra\\")));
    }
}
