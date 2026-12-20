//! A project's bot grants, continued: Add bot waits for a current grants list, a write whose outcome is unknown reads
//! the list again, Retry after a failed refresh, the organization's bots read again each time Add bot opens, and each
//! answer guard (epoch, generation, write number) called directly with a stale answer.

use gpui_kit::TestAppContext;
use nexus_desktop_services::gateway_call::Verb;
use serde_json::json;

use super::{Fixture, PROJECT, fixture, grant, grants, org_bots, refused, rows, state};
use crate::project_parts::Which;

/// The scope the fixture's mode runs in.
const SCOPE: &str = "https://g.test|p1|acme";

impl Fixture {
    /// Whether Add bot may offer bots now.
    fn can_add(&self, cx: &mut TestAppContext) -> bool {
        self.mode.read_with(cx, |mode, _| {
            mode.page(PROJECT).is_some_and(|page| page.grants.can_add())
        })
    }

    /// The ids Add bot offers now.
    fn addable(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.mode.read_with(cx, |mode, _| {
            mode.page(PROJECT)
                .map(|page| page.grants.addable().into_iter().map(|bot| bot.id).collect())
                .unwrap_or_default()
        })
    }

    /// The grants' epoch and generation now.
    fn marks(&self, cx: &mut TestAppContext) -> (u64, u64) {
        self.mode.read_with(cx, |mode, _| {
            let grants = &mode.page(PROJECT).unwrap().grants;
            (grants.epoch(), grants.generation)
        })
    }

    /// Bot `bot`'s write number on its way.
    fn write_number(&self, bot: &str, cx: &mut TestAppContext) -> u64 {
        self.mode
            .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.writes[bot].0)
    }

    fn refresh_bots(&self, cx: &mut TestAppContext) {
        self.mode.update(cx, |mode, cx| mode.refresh_grant_bots(PROJECT, cx));
        cx.run_until_parked();
    }

    fn bot_reads(&self) -> usize {
        self.gateway.count(Verb::Get, nexus_client::bots::BOTS)
    }

    /// Demote, then let a fresh Memory read and its grants read make the person an admin with rows again.
    fn demote_and_restore(&self, cx: &mut TestAppContext) {
        self.read_memory(cx);
        self.answer(Verb::Get, &super::memory(), state(false, true), cx);
        self.read_memory(cx);
        self.answer(Verb::Get, &super::memory(), state(true, true), cx);
        self.answer(Verb::Get, &grants(), rows(), cx);
    }
}

#[gpui_kit::test]
fn add_offers_nothing_while_the_bots_are_read_and_the_grants_are_not(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &super::memory(), state(true, true), cx);
    // The catalog answers first: every bot is known, no grant is.
    f.answer(Verb::Get, nexus_client::bots::BOTS, org_bots(), cx);
    assert!(!f.can_add(cx));
    assert!(f.addable(cx).is_empty(), "no bot is offered before the grants");
    // An add sent anyway sends nothing: bot_a reads already, and a PUT would overwrite it.
    f.add_grant("bot_a", cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_a")), 0);
    f.answer(Verb::Get, &grants(), rows(), cx);
    assert!(f.can_add(cx));
    assert_eq!(f.addable(cx), ["bot_b"], "only the bot with no grant");
}

#[gpui_kit::test]
fn add_offers_nothing_while_a_write_reads_the_grants_again(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    assert_eq!(f.addable(cx), ["bot_b"]);
    f.set_grant("bot_a", true, cx);
    f.answer(Verb::Put, &grant("bot_a"), Ok(json!({ "botId": "bot_a" })), cx);
    assert!(f.gateway.waits(Verb::Get, &grants()), "the refresh is on its way");
    assert!(!f.can_add(cx));
    assert!(f.addable(cx).is_empty());
    f.add_grant("bot_b", cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_b")), 0);
    f.answer(Verb::Get, &grants(), rows(), cx);
    assert_eq!(f.addable(cx), ["bot_b"]);
}

#[gpui_kit::test]
fn a_write_with_an_unknown_outcome_reads_the_grants_again(cx: &mut TestAppContext) {
    let unknown = [
        refused(500, "internal"),
        refused(503, "unavailable"),
        Err(nexus_client::Error::Transport(nexus_client::Transport::Timeout)),
        Err(nexus_client::Error::Transport(nexus_client::Transport::Unreachable(
            "reset".into(),
        ))),
    ];
    for answer in unknown {
        let f = fixture(cx);
        f.admin_with_rows(cx);
        f.set_grant("bot_a", true, cx);
        let shown = format!("{answer:?}");
        f.answer(Verb::Put, &grant("bot_a"), answer, cx);
        assert!(!f.busy("bot_a", cx), "{shown}");
        assert!(f.line("bot_a", cx).is_some(), "{shown}: the row says why");
        assert_eq!(f.grant_reads(), 2, "{shown}: the write may have landed");
    }
}

#[gpui_kit::test]
fn a_definite_refusal_reads_nothing_again(cx: &mut TestAppContext) {
    for (status, code) in [
        (400, "invalid_request"),
        (404, "bot_not_found"),
        (409, "project_archived"),
    ] {
        let f = fixture(cx);
        f.admin_with_rows(cx);
        f.remove_grant("bot_a", cx);
        f.answer(Verb::Delete, &grant("bot_a"), refused(status, code), cx);
        assert!(f.line("bot_a", cx).is_some(), "{status}");
        assert_eq!(f.grant_reads(), 1, "{status}: nothing changed");
    }
}

#[gpui_kit::test]
fn a_failed_refresh_keeps_the_rows_and_retry_reads_them_again(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.answer(Verb::Get, &grants(), refused(500, "internal"), cx);
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
    let error = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.error.clone());
    assert!(error.is_some(), "the error shows beside the cached rows");
    assert!(!f.can_add(cx), "stale rows offer no bot");
    // Retry reads the grants again.
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    assert_eq!(f.grant_reads(), 3);
    assert!(f.gateway.waits(Verb::Get, &grants()));
    f.answer(Verb::Get, &grants(), rows(), cx);
    let error = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.error.clone());
    assert_eq!(error, None);
    assert!(f.can_add(cx));
}

#[gpui_kit::test]
fn each_add_bot_open_reads_the_bots_again_but_never_twice_at_once(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    assert_eq!(f.bot_reads(), 1);
    f.refresh_bots(cx);
    assert_eq!(f.bot_reads(), 2, "opening reads the bots again");
    f.refresh_bots(cx);
    assert_eq!(f.bot_reads(), 2, "no second read while one is on its way");
    let newer = json!({ "bots": [
        { "id": "bot_a", "name": "Shepherd" }, { "id": "bot_b", "name": "Scribe" }, { "id": "bot_n", "name": "New" }
    ]});
    f.answer(Verb::Get, nexus_client::bots::BOTS, Ok(newer), cx);
    assert_eq!(f.addable(cx), ["bot_b", "bot_n"], "a bot made since shows");
    f.refresh_bots(cx);
    assert_eq!(f.bot_reads(), 3);
    // A failed read keeps the bots read last.
    f.answer(Verb::Get, nexus_client::bots::BOTS, refused(500, "internal"), cx);
    assert_eq!(f.addable(cx), ["bot_b", "bot_n"]);
}

#[gpui_kit::test]
fn a_grants_answer_from_an_older_epoch_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    let (epoch, generation) = f.marks(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &super::memory(), state(false, true), cx);
    assert_eq!(f.rows(cx), None);
    f.mode.update(cx, |mode, cx| {
        mode.grants_read(SCOPE, PROJECT, epoch, generation, rows(), cx)
    });
    assert_eq!(
        f.rows(cx),
        None,
        "an answer from before the demotion brings no rows back"
    );
}

#[gpui_kit::test]
fn a_grants_answer_from_a_superseded_read_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    let (epoch, generation) = f.marks(cx);
    let empty = Ok(json!({ "grants": [] }));
    f.mode.update(cx, |mode, cx| {
        mode.grants_read(SCOPE, PROJECT, epoch, generation - 1, empty, cx)
    });
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
    let reading = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.reading());
    assert!(reading, "the newest read still waits");
}

#[gpui_kit::test]
fn a_memory_answer_from_an_older_epoch_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    let (epoch, _) = f.marks(cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.answer(Verb::Get, &grants(), refused(403, "project_admin_required"), cx);
    assert_eq!(f.admin(cx), Some(false));
    let admin = nexus_client::project_memory::read_state(&state(true, true).unwrap());
    f.mode.update(cx, |mode, cx| {
        mode.memory_read(SCOPE, PROJECT, epoch, Ok(Some(admin)), cx)
    });
    cx.run_until_parked();
    assert_eq!(f.admin(cx), Some(false));
    assert_eq!(f.grant_reads(), 2, "no grants read");
}

#[gpui_kit::test]
fn a_write_answer_with_an_older_write_number_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    let (epoch, _) = f.marks(cx);
    let write = f.write_number("bot_a", cx);
    for answer in [Ok(json!({ "botId": "bot_a" })), refused(500, "internal")] {
        f.mode.update(cx, |mode, cx| {
            mode.grant_written(
                PROJECT,
                "bot_a",
                epoch,
                write - 1,
                Some(true),
                "Access wasn't changed.",
                answer,
                cx,
            )
        });
        cx.run_until_parked();
        assert!(f.busy("bot_a", cx), "the newer write still saves");
        assert_eq!(f.line("bot_a", cx), None);
        assert_eq!(f.grant_reads(), 1);
    }
}

#[gpui_kit::test]
fn a_write_answer_from_an_older_epoch_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    let (old, _) = f.marks(cx);
    f.demote_and_restore(cx);
    f.set_grant("bot_a", true, cx);
    let write = f.write_number("bot_a", cx);
    let reads = f.grant_reads();
    // The same write number, from before the demotion.
    f.mode.update(cx, |mode, cx| {
        let answer = Ok(json!({ "botId": "bot_a" }));
        mode.grant_written(
            PROJECT,
            "bot_a",
            old,
            write,
            Some(true),
            "Access wasn't changed.",
            answer,
            cx,
        )
    });
    cx.run_until_parked();
    assert!(f.busy("bot_a", cx));
    assert_eq!(f.grant_reads(), reads);
}
