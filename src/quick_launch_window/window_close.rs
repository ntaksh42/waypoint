//! ウィンドウを閉じる要求 (FR-9.8.5) と、その後の一覧更新。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, IsWindowVisible, KillTimer, PostMessageW, SetTimer, WM_CLOSE,
};

use super::{RowKind, STATE, alias_edit, input, search};
use crate::quick_launch::Action;
use crate::window_instance::WindowInstance;

pub(super) const CLOSE_WINDOW_TIMER: usize = 2;
/// 保存ダイアログのキャンセル等で閉じなかった場合にポーリングを打ち切る上限 (#312)。
const CLOSE_POLL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub(in crate::quick_launch_window) struct PendingWindowClose {
    pub(super) hwnd: isize,
    pub(super) instance: Option<WindowInstance>,
    pub(super) started_at: Instant,
}

impl PendingWindowClose {
    pub(super) fn new(hwnd: isize, instance: Option<WindowInstance>) -> Self {
        Self {
            hwnd,
            instance,
            started_at: Instant::now(),
        }
    }

    pub(super) fn is_timed_out(&self, now: Instant) -> bool {
        now.duration_since(self.started_at) >= CLOSE_POLL_TIMEOUT
    }
}

/// 元のウィンドウがまだ開いていて表示中かを確認する。
/// `WindowInstance` が取れる場合は HWND 再利用も検出する (#312)。
fn is_same_window_open(pending: &PendingWindowClose) -> bool {
    if pending
        .instance
        .is_some_and(|instance| !instance.is_current())
    {
        return false;
    }
    let hwnd = HWND(pending.hwnd as *mut _);
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// ウィンドウへ閉じる要求を送り、実際に閉じるまでは候補を残す。
pub(super) fn close_selected_window() {
    let Some(entry) = input::selected_entry() else {
        return;
    };
    let Some(hwnd) = entry.action.window_handle() else {
        return;
    };
    if entry.action.is_stale_window_alias() {
        STATE.with(search::update_results);
        return;
    }
    let instance = match &entry.action {
        Action::FocusAliasedWindow(instance) => Some(*instance),
        _ => WindowInstance::read(hwnd),
    };
    let target = HWND(hwnd as *mut _);
    if unsafe { PostMessageW(Some(target), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
        // 既に破棄済みの HWND だけ一覧から外す (UIPI による拒否では残す: #312)
        if unsafe { !IsWindow(Some(target)).as_bool() } {
            let redraw = STATE.with(|state| {
                let mut state = state.borrow_mut();
                state.index.remove_window(hwnd);
                state.previous_query = None;
                !state.has_external_results()
            });
            if redraw {
                STATE.with(alias_edit::refresh_keeping_selection);
            }
        }
        return;
    }
    let window = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state
            .pending_window_closes
            .iter()
            .any(|pending| pending.hwnd == hwnd)
        {
            state
                .pending_window_closes
                .push(PendingWindowClose::new(hwnd, instance));
        }
        state.window
    });
    if let Some(window) = window {
        unsafe {
            SetTimer(Some(window), CLOSE_WINDOW_TIMER, 250, None);
        }
    }
}

pub(super) fn poll(window: HWND) {
    if alias_edit::is_active() || super::action_menu::is_active() {
        return;
    }
    let now = Instant::now();
    let (closed, waiting, redraw) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut closed = Vec::new();
        state.pending_window_closes.retain(|pending| {
            if !is_same_window_open(pending) {
                closed.push(pending.hwnd);
                return false;
            }
            !pending.is_timed_out(now)
        });
        for hwnd in &closed {
            state.index.remove_window(*hwnd);
        }
        if !closed.is_empty() {
            state.previous_query = None;
        }
        (
            closed,
            !state.pending_window_closes.is_empty(),
            !state.has_external_results(),
        )
    });
    if !waiting {
        unsafe {
            let _ = KillTimer(Some(window), CLOSE_WINDOW_TIMER);
        }
    }
    if closed.is_empty() || !redraw {
        return;
    }

    let list = STATE.with(|state| state.borrow().list);
    let row = input::current_selection(list);
    let selected_closed = row
        .and_then(|row| STATE.with(|state| input::entry_at_row(&state.borrow(), row)))
        .and_then(|entry| entry.action.window_handle())
        .is_some_and(|hwnd| closed.contains(&hwnd));
    STATE.with(alias_edit::refresh_keeping_selection);
    if let Some(row) = row.filter(|_| selected_closed) {
        let next = STATE.with(|state| {
            let state = state.borrow();
            (row..state.rows.len())
                .find(|&index| matches!(state.rows[index], RowKind::Item(_)))
                .or_else(|| input::last_selectable_row(&state.rows))
        });
        if let Some(next) = next {
            input::select_at(list, next);
        }
    }
}

pub(super) fn stop(window: HWND) {
    let had_pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let had_pending = !state.pending_window_closes.is_empty();
        state.pending_window_closes.clear();
        had_pending
    });
    if had_pending {
        unsafe {
            let _ = KillTimer(Some(window), CLOSE_WINDOW_TIMER);
        }
    }
}
