use std::time::{Duration, Instant};

use super::super::draw::everything_flags_reserved_width;
use super::super::draw_row::max_branch_tag_width;
use super::super::keys::{is_ctrl_without_alt, is_key_repeat};
use super::super::window_close::PendingWindowClose;

#[test]
fn everything_flags_reserved_width_tracks_active_flags() {
    let flags = crate::everything::MATCH_CASE | crate::everything::REGEX;
    assert_eq!(everything_flags_reserved_width(flags, false, 96), 0);
    assert_eq!(everything_flags_reserved_width(0, true, 96), 0);
    // "Cc" = (20 + 16) + 6 gap = 42, ".*" = (20 + 16) + 6 gap = 42
    assert_eq!(everything_flags_reserved_width(flags, true, 96), 84);
    assert!(
        everything_flags_reserved_width(crate::everything::MATCH_WHOLE_WORD, true, 192)
            > everything_flags_reserved_width(crate::everything::MATCH_WHOLE_WORD, true, 96)
    );
}

#[test]
fn ctrl_without_alt_ignores_altgr_combinations() {
    assert!(is_ctrl_without_alt(true, false));
    assert!(!is_ctrl_without_alt(true, true));
    assert!(!is_ctrl_without_alt(false, true));
    assert!(!is_ctrl_without_alt(false, false));
}

#[test]
fn is_key_repeat_checks_previous_down_bit() {
    assert!(!is_key_repeat(0));
    assert!(!is_key_repeat(1));
    assert!(is_key_repeat(1 << 30));
    assert!(is_key_repeat((1 << 30) | 1));
}

#[test]
fn max_branch_tag_width_caps_long_branches_and_hides_on_narrow_rows() {
    assert_eq!(max_branch_tag_width(0, 800, 96), 180);
    // TEXT_LEFT(44) + MIN_NAME_WIDTH(160) + 12 = 216
    assert_eq!(max_branch_tag_width(0, 216 + 100, 96), 100);
    assert_eq!(max_branch_tag_width(0, 216 + 10, 96), 0);
}

#[test]
fn pending_window_close_times_out_after_limit() {
    let pending = PendingWindowClose::new(1, None);
    assert!(!pending.is_timed_out(pending.started_at + Duration::from_secs(9)));
    assert!(pending.is_timed_out(pending.started_at + Duration::from_secs(10)));
    assert!(pending.is_timed_out(Instant::now() + Duration::from_secs(60)));
}
