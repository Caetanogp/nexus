//! An open window reads the new-device notices at sign-in and once every poll after, from one loop.

use super::{DeviceNotice, POLL};
use gpui_kit::{AppContext, Entity, TestAppContext};

fn reads(notice: &Entity<DeviceNotice>, cx: &mut TestAppContext) -> usize {
    notice.read_with(cx, |notice, _| notice.reads)
}

fn sign_in(notice: &Entity<DeviceNotice>, cx: &mut TestAppContext) {
    notice.update(cx, |notice, cx| notice.watch(None, cx));
}

/// Each poll reads once: the loop does not start another loop, so the reads grow by one a poll, not double.
#[gpui_kit::test]
fn each_poll_reads_once_from_one_loop(cx: &mut TestAppContext) {
    let notice = cx.new(|_| DeviceNotice::default());
    sign_in(&notice, cx);
    cx.run_until_parked();
    assert_eq!(reads(&notice, cx), 1, "sign-in reads once");
    for tick in 1..=4 {
        cx.executor().advance_clock(POLL);
        cx.run_until_parked();
        assert_eq!(reads(&notice, cx), 1 + tick, "poll {tick} reads once");
    }
}

/// A second sign-in in the same window reads at once and starts no second loop.
#[gpui_kit::test]
fn a_second_sign_in_starts_no_second_loop(cx: &mut TestAppContext) {
    let notice = cx.new(|_| DeviceNotice::default());
    sign_in(&notice, cx);
    sign_in(&notice, cx);
    cx.run_until_parked();
    assert_eq!(reads(&notice, cx), 2);
    cx.executor().advance_clock(POLL);
    cx.run_until_parked();
    assert_eq!(reads(&notice, cx), 3, "one loop, so one read a poll");
}

/// A sign-out keeps the one loop and shows no card; the next sign-in starts no second loop.
#[gpui_kit::test]
fn a_sign_out_shows_nothing_and_keeps_one_loop(cx: &mut TestAppContext) {
    let notice = cx.new(|_| DeviceNotice::default());
    sign_in(&notice, cx);
    notice.update(cx, |notice, cx| notice.forget(cx));
    assert!(!notice.read_with(cx, |notice, _| notice.showing()));
    sign_in(&notice, cx);
    cx.run_until_parked();
    assert_eq!(reads(&notice, cx), 2);
    cx.executor().advance_clock(POLL);
    cx.run_until_parked();
    assert_eq!(reads(&notice, cx), 3, "still one loop");
}
