//! A project's bot grants, continued: Add bot's own action, which adds only a bot with no grant in a current list,
//! and a write whose outcome is unknown, which says it is checking until a grants read settles it.

use gpui_kit::TestAppContext;
use nexus_desktop_services::gateway_call::Verb;
use serde_json::{Value, json};

use super::{PROJECT, fixture, grant, grants, refused, rows};
use crate::project_memory_grant_writes::CHECKING;
use crate::project_parts::Which;

/// The grants after the change landed: Shepherd reads and writes, Scribe reads, and the gone bot's grant is removed.
fn changed() -> nexus_client::Result<Value> {
    Ok(json!({ "grants": [
        { "botId": "bot_a", "projectId": PROJECT, "read": true, "write": true },
        { "botId": "bot_b", "projectId": PROJECT, "read": true, "write": false },
        { "botId": "bot_z", "projectId": PROJECT, "read": false, "write": false }
    ]}))
}

/// A write answered with no outcome: the Gateway timed out.
fn timed_out() -> nexus_client::Result<Value> {
    Err(nexus_client::Error::Transport(nexus_client::Transport::Timeout))
}

#[gpui_kit::test]
fn add_sends_read_only_for_a_bot_with_no_grant(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.add_grant("bot_b", cx);
    let add = f.gateway.last();
    assert_eq!((add.verb, add.path.as_str()), (Verb::Put, grant("bot_b").as_str()));
    assert_eq!(add.body, Some(json!({ "read": true, "write": false })));
}

#[gpui_kit::test]
fn add_sends_nothing_for_a_bot_a_refresh_showed_has_a_grant(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    // The picker drew Scribe; a refresh then shows Scribe reads and writes.
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    let scribe_writes = json!({ "grants": [{ "botId": "bot_b", "projectId": PROJECT, "read": true, "write": true }] });
    f.answer(Verb::Get, &grants(), Ok(scribe_writes), cx);
    f.add_grant("bot_b", cx);
    assert_eq!(
        f.gateway.count(Verb::Put, &grant("bot_b")),
        0,
        "the grant stays read and write"
    );
}

#[gpui_kit::test]
fn add_sends_nothing_while_the_list_is_not_ready(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.add_grant("bot_b", cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_b")), 0, "a read is on its way");
    f.answer(Verb::Get, &grants(), refused(500, "internal"), cx);
    f.add_grant("bot_b", cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_b")), 0, "the last read failed");
}

#[gpui_kit::test]
fn an_unknown_outcome_says_it_is_checking_while_the_list_is_read(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.answer(Verb::Put, &grant("bot_a"), refused(502, "bad_gateway"), cx);
    assert!(f.gateway.waits(Verb::Get, &grants()));
    assert_eq!(f.line("bot_a", cx).as_deref(), Some(CHECKING));
    // A definite refusal says why at once, with no check.
    f.add_grant("bot_b", cx);
    assert_eq!(
        f.gateway.count(Verb::Put, &grant("bot_b")),
        0,
        "not while the list is read"
    );
    f.answer(Verb::Get, &grants(), rows(), cx);
    f.add_grant("bot_b", cx);
    f.answer(Verb::Put, &grant("bot_b"), refused(404, "bot_not_found"), cx);
    let line = f.line("bot_b", cx).expect("the refusal");
    assert!(line.starts_with("The bot wasn't added."), "{line}");
}

#[gpui_kit::test]
fn a_read_that_shows_the_change_clears_the_check(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.remove_grant("bot_gone", cx);
    f.add_grant("bot_b", cx);
    f.answer(Verb::Put, &grant("bot_a"), timed_out(), cx);
    f.answer(Verb::Delete, &grant("bot_gone"), timed_out(), cx);
    f.answer(Verb::Put, &grant("bot_b"), refused(503, "unavailable"), cx);
    for bot in ["bot_a", "bot_gone", "bot_b"] {
        assert_eq!(f.line(bot, cx).as_deref(), Some(CHECKING), "{bot}");
    }
    f.answer(Verb::Get, &grants(), changed(), cx);
    for bot in ["bot_a", "bot_gone", "bot_b"] {
        assert_eq!(f.line(bot, cx), None, "{bot}: it saved");
    }
}

#[gpui_kit::test]
fn a_read_without_the_change_says_it_failed(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.add_grant("bot_b", cx);
    f.answer(Verb::Put, &grant("bot_a"), timed_out(), cx);
    f.answer(Verb::Put, &grant("bot_b"), timed_out(), cx);
    f.answer(Verb::Get, &grants(), rows(), cx);
    let changed = f.line("bot_a", cx).expect("bot_a's line");
    assert!(changed.starts_with("Access wasn't changed."), "{changed}");
    let added = f.line("bot_b", cx).expect("bot_b's line");
    assert!(added.starts_with("The bot wasn't added."), "{added}");
}

#[gpui_kit::test]
fn a_failed_check_shows_the_refresh_error_and_retry_settles_it(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.answer(Verb::Put, &grant("bot_a"), timed_out(), cx);
    f.answer(Verb::Get, &grants(), refused(500, "internal"), cx);
    assert_eq!(f.line("bot_a", cx), None, "nothing is being checked now");
    let error = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.error.clone());
    assert!(error.is_some(), "the refresh error and its Retry show");
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.answer(Verb::Get, &grants(), rows(), cx);
    let line = f.line("bot_a", cx).expect("the retry settles it");
    assert!(line.starts_with("Access wasn't changed."), "{line}");
}

#[gpui_kit::test]
fn a_dropped_check_leaves_no_checking_line(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.answer(Verb::Put, &grant("bot_a"), timed_out(), cx);
    assert_eq!(f.line("bot_a", cx).as_deref(), Some(CHECKING));
    // The grants route goes away: the check can never settle.
    f.answer(Verb::Get, &grants(), refused(404, "not_found"), cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.answer(Verb::Get, &grants(), rows(), cx);
    for bot in ["bot_a", "bot_gone", "bot_z"] {
        assert_eq!(f.line(bot, cx), None, "{bot}");
    }
}

#[gpui_kit::test]
fn a_remove_settles_only_when_the_row_is_gone(cx: &mut TestAppContext) {
    // Zed's row has no access; a remove deletes it, so the row still there means the remove did not land.
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.remove_grant("bot_z", cx);
    f.answer(Verb::Delete, &grant("bot_z"), timed_out(), cx);
    f.answer(Verb::Get, &grants(), rows(), cx);
    let line = f.line("bot_z", cx).expect("the row is still there");
    assert!(line.starts_with("Access wasn't removed."), "{line}");

    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.remove_grant("bot_z", cx);
    f.answer(Verb::Delete, &grant("bot_z"), timed_out(), cx);
    let without = json!({ "grants": [{ "botId": "bot_a", "projectId": PROJECT, "read": true, "write": false }] });
    f.answer(Verb::Get, &grants(), Ok(without), cx);
    assert_eq!(f.line("bot_z", cx), None, "the row is gone: it saved");
}
