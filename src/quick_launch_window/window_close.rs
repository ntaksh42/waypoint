//! ウィンドウを閉じる要求 (FR-9.8.5) と、その後の一覧更新。

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindowVisible, KillTimer, PostMessageW, SetTimer, WM_CLOSE,
};

use super::{RowKind, STATE, alias_edit, input, search};

pub(super) const CLOSE_WINDOW_TIMER: usize = 2;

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
    if unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err()
    {
        return;
    }
    let window = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state.pending_window_closes.contains(&hwnd) {
            state.pending_window_closes.push(hwnd);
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
    let (closed, waiting, redraw) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut closed = Vec::new();
        state.pending_window_closes.retain(|&hwnd| {
            let visible = unsafe { IsWindowVisible(HWND(hwnd as *mut _)).as_bool() };
            if !visible {
                closed.push(hwnd);
            }
            visible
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
            !state.has_azure_live_results(),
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
