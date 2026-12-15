//! Rename and delete a bot. Shares `bots_tests.rs`'s fake Gateway.

use gpui_kit::TestAppContext;
use nexus_client::error::CoreError;
use serde_json::json;

use super::*;

const BOT_A: &str = "/v1/bots/bot_a";

/// Enter `acme` with its list read, and bot_a's runs read.
fn listed_in(cx: &mut TestAppContext) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.gateway.answer("/v1/bots/bot_a/runs", Ok(json!({ "runs": [] })));
    cx.run_until_parked();
    f.take_events();
    f
}

fn refused(status: u16, message: &str) -> nexus_client::Result<Value> {
    Err(CoreError {
        status,
        message: message.into(),
        code: None,
        interval: None,
        details: None,
    }
    .into())
}

#[gpui_kit::test]
fn a_rename_patches_the_name_and_the_answered_bot_replaces_it(cx: &mut TestAppContext) {
    let f = listed_in(cx);
    f.bots.update(cx, |bots, cx| bots.rename("bot_a", "Fix CI".into(), cx));
    let (verb, path, body) = f.gateway.sent.borrow().last().cloned().expect("a call");
    assert_eq!((verb, path.as_str()), (Verb::Patch, BOT_A));
    assert_eq!(body, Some(json!({ "name": "Fix CI" })));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.renaming("bot_a"), &WriteState::Sending));

    f.gateway.answer(BOT_A, Ok(bot("bot_a", "custom", "Fix CI")));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.renaming("bot_a"), &WriteState::Idle);
        assert_eq!(bots.bot("bot_a").map(|bot| bot.name.as_str()), Some("Fix CI"));
    });
    assert_eq!(f.take_events(), [BotsEvent::Updated("bot_a".into())]);
}

#[gpui_kit::test]
fn a_failed_rename_keeps_the_old_name_and_says_why(cx: &mut TestAppContext) {
    let f = listed_in(cx);
    f.bots.update(cx, |bots, cx| bots.rename("bot_a", "Fix CI".into(), cx));
    f.gateway.answer(BOT_A, offline());
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.renaming("bot_a"), &WriteState::Failed("offline".into()));
        assert_eq!(bots.bot("bot_a").map(|bot| bot.name.as_str()), Some("Alpha"));
    });
}

#[gpui_kit::test]
fn a_delete_takes_the_bot_and_what_was_read_for_it_out(cx: &mut TestAppContext) {
    let f = listed_in(cx);
    f.bots.update(cx, |bots, cx| bots.delete("bot_a", cx));
    let (verb, path, body) = f.gateway.sent.borrow().last().cloned().expect("a call");
    assert_eq!((verb, path.as_str(), body), (Verb::Delete, BOT_A, None));
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.deleting("bot_a"), &WriteState::Sending);
        assert!(bots.bot("bot_a").is_some(), "it stays until Gateway answers");
    });

    f.gateway.answer(BOT_A, Ok(json!({ "deleted": true })));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(bots.bot("bot_a").is_none());
        assert_eq!(bots.runs("bot_a"), &Load::Idle);
        assert_eq!(bots.deleting("bot_a"), &WriteState::Idle);
        assert_eq!(bots.list().ready().map(Vec::len), Some(2));
    });
    assert_eq!(
        f.take_events(),
        [BotsEvent::Deleted {
            id: "bot_a".into(),
            name: "Alpha".into()
        }]
    );
}

#[gpui_kit::test]
fn a_bot_gone_already_counts_as_deleted(cx: &mut TestAppContext) {
    let f = listed_in(cx);
    f.bots.update(cx, |bots, cx| bots.delete("bot_a", cx));
    f.gateway.answer(BOT_A, refused(404, "not found"));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| assert!(bots.bot("bot_a").is_none()));
    assert!(matches!(&f.take_events()[..], [BotsEvent::Deleted { id, .. }] if id == "bot_a"));
}

#[gpui_kit::test]
fn a_refused_delete_keeps_the_bot_and_says_why(cx: &mut TestAppContext) {
    let f = listed_in(cx);
    f.bots.update(cx, |bots, cx| bots.delete("bot_a", cx));
    f.gateway.answer(BOT_A, refused(409, "Nexus can't be deleted."));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(bots.bot("bot_a").is_some());
        assert_eq!(
            bots.deleting("bot_a"),
            &WriteState::Failed("Nexus can't be deleted.".into())
        );
    });
    assert_eq!(
        f.take_events(),
        [BotsEvent::DeleteFailed {
            id: "bot_a".into(),
            error: "Nexus can't be deleted.".into()
        }]
    );
}
