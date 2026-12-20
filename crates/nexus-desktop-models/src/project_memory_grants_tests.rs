//! A project's bot grants against a recording Gateway that parks each call until the test answers it: who reads them,
//! what each write sends, and the races between a demotion and the answers still on their way.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::{AppContext, Entity, TestAppContext};
use nexus_desktop_services::gateway_call::{DetailedRequest, Verb};
use serde_json::{Value, json};

use super::access_line;
use crate::gateway_projects::ProjectsGateway;
use crate::project_memory_grant_writes::grant_refusal;
use crate::project_parts::Which;
use crate::projects_mode::{Mode, ProjectsMode};

const PROJECT: &str = "web";

/// One call as the Gateway saw it.
#[derive(Clone, Debug)]
struct Call {
    verb: Verb,
    path: String,
    body: Option<Value>,
    key: Option<String>,
    if_match: Option<String>,
}

/// A parked call: its verb and path, and where its answer goes.
type Parked = (Verb, String, oneshot::Sender<nexus_client::Result<Value>>);

/// A Gateway that keeps every call and parks it until the test answers it.
#[derive(Default)]
struct Recorder {
    sent: RefCell<Vec<Call>>,
    waiting: RefCell<Vec<Parked>>,
}

impl Recorder {
    fn park(&self, call: Call) -> DetailedRequest {
        let (tx, rx) = oneshot::channel();
        self.waiting.borrow_mut().push((call.verb, call.path.clone(), tx));
        self.sent.borrow_mut().push(call);
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err(nexus_client::error::Transport::Other("dropped".into()).into()))
        })
    }

    /// Answer the oldest call on `verb` and `path` whose caller still waits.
    fn answer(&self, verb: Verb, path: &str, answer: nexus_client::Result<Value>) {
        self.send(verb, path, answer, false);
    }

    /// Answer the oldest call on `verb` and `path` whose caller stopped waiting: an answer that comes too late.
    fn answer_late(&self, verb: Verb, path: &str, answer: nexus_client::Result<Value>) {
        self.send(verb, path, answer, true);
    }

    fn send(&self, verb: Verb, path: &str, answer: nexus_client::Result<Value>, late: bool) {
        let mut waiting = self.waiting.borrow_mut();
        let at = waiting
            .iter()
            .position(|(sent, waits, tx)| *sent == verb && waits == path && tx.is_canceled() == late)
            .unwrap_or_else(|| panic!("no {verb:?} {path} (late: {late}) waits"));
        let (_, _, tx) = waiting.remove(at);
        let _ = tx.send(answer);
    }

    /// Whether a caller still waits on `verb` and `path`.
    fn waits(&self, verb: Verb, path: &str) -> bool {
        self.waiting
            .borrow()
            .iter()
            .any(|(sent, waits, tx)| *sent == verb && waits == path && !tx.is_canceled())
    }

    /// How many calls went to `verb` and `path`.
    fn count(&self, verb: Verb, path: &str) -> usize {
        self.sent
            .borrow()
            .iter()
            .filter(|call| call.verb == verb && call.path == path)
            .count()
    }

    fn last(&self) -> Call {
        self.sent.borrow().last().cloned().expect("a call")
    }
}

impl ProjectsGateway for Recorder {
    fn list(&self) -> DetailedRequest {
        unreachable!("the tests read no list")
    }

    fn rename(&self, _: &str, _: &str) -> DetailedRequest {
        unreachable!("the tests rename nothing")
    }

    fn saved_list(&self) -> Option<(Value, i64)> {
        None
    }

    fn read(&self, path: &str) -> DetailedRequest {
        self.park(Call {
            verb: Verb::Get,
            path: path.into(),
            body: None,
            key: None,
            if_match: None,
        })
    }

    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, key: String) -> DetailedRequest {
        self.park(Call {
            verb,
            path,
            body,
            key: Some(key),
            if_match: None,
        })
    }

    fn write_matched(
        &self,
        verb: Verb,
        path: String,
        body: Option<Value>,
        key: String,
        if_match: String,
    ) -> DetailedRequest {
        self.park(Call {
            verb,
            path,
            body,
            key: Some(key),
            if_match: Some(if_match),
        })
    }
}

fn memory() -> String {
    nexus_client::project_memory::memory(PROJECT)
}

fn grants() -> String {
    nexus_client::project_memory::grants(PROJECT)
}

fn grant(bot: &str) -> String {
    nexus_client::project_memory::grant(PROJECT, bot)
}

fn state(admin: bool, enabled: bool) -> nexus_client::Result<Value> {
    Ok(
        json!({ "projectId": PROJECT, "enabled": enabled, "memberWrite": false, "version": 3,
               "access": { "read": true, "write": true, "admin": admin } }),
    )
}

fn refused(status: u16, code: &str) -> nexus_client::Result<Value> {
    let body = json!({ "error": { "code": code, "message": code } }).to_string();
    Err(nexus_client::error::failed_answer(status, &body).into())
}

/// Shepherd reads; a bot not in the organization's list reads and writes; Scribe has a grant with no access.
fn rows() -> nexus_client::Result<Value> {
    Ok(json!({ "grants": [
        { "botId": "bot_a", "projectId": PROJECT, "read": true, "write": false, "grantedBy": "p1",
          "updatedAt": "2026-12-01T00:00:00Z" },
        { "botId": "bot_gone", "projectId": PROJECT, "read": true, "write": true, "grantedBy": "u9" },
        { "botId": "bot_z", "projectId": PROJECT, "read": false, "write": false, "grantedBy": "p1" }
    ]}))
}

fn org_bots() -> nexus_client::Result<Value> {
    Ok(json!({ "bots": [
        { "id": "bot_a", "name": "Shepherd" }, { "id": "bot_b", "name": "Scribe" }, { "id": "bot_z", "name": "Zed" }
    ]}))
}

struct Fixture {
    mode: Entity<ProjectsMode>,
    gateway: Rc<Recorder>,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let gateway = Rc::new(Recorder::default());
    let calls = gateway.clone() as Rc<dyn ProjectsGateway>;
    let mode = cx.new(|_| ProjectsMode {
        scope: Some("https://g.test|p1|acme".into()),
        mode: Mode::Gateway,
        gateway: Some(calls),
        ..Default::default()
    });
    Fixture { mode, gateway }
}

impl Fixture {
    fn read_memory(&self, cx: &mut TestAppContext) {
        self.mode
            .update(cx, |mode, cx| mode.load_part(PROJECT, Which::Memory, cx));
        cx.run_until_parked();
    }

    fn answer(&self, verb: Verb, path: &str, answer: nexus_client::Result<Value>, cx: &mut TestAppContext) {
        self.gateway.answer(verb, path, answer);
        cx.run_until_parked();
    }

    fn answer_late(&self, verb: Verb, path: &str, answer: nexus_client::Result<Value>, cx: &mut TestAppContext) {
        self.gateway.answer_late(verb, path, answer);
        cx.run_until_parked();
    }

    /// An admin's page with its grants and the organization's bots read.
    fn admin_with_rows(&self, cx: &mut TestAppContext) {
        self.read_memory(cx);
        self.answer(Verb::Get, &memory(), state(true, true), cx);
        self.answer(Verb::Get, &grants(), rows(), cx);
        self.answer(Verb::Get, nexus_client::bots::BOTS, org_bots(), cx);
    }

    fn set_grant(&self, bot: &str, write: bool, cx: &mut TestAppContext) {
        self.mode.update(cx, |mode, cx| mode.set_grant(PROJECT, bot, write, cx));
        cx.run_until_parked();
    }

    fn add_grant(&self, bot: &str, cx: &mut TestAppContext) {
        self.mode.update(cx, |mode, cx| mode.add_grant(PROJECT, bot, cx));
        cx.run_until_parked();
    }

    fn remove_grant(&self, bot: &str, cx: &mut TestAppContext) {
        self.mode.update(cx, |mode, cx| mode.remove_grant(PROJECT, bot, cx));
        cx.run_until_parked();
    }

    /// The bot ids of the rows shown; None while hidden.
    fn rows(&self, cx: &mut TestAppContext) -> Option<Vec<String>> {
        self.mode.read_with(cx, |mode, _| {
            let rows = mode.page(PROJECT)?.grants.rows.as_ref()?;
            Some(rows.iter().map(|row| row.bot_id.clone()).collect())
        })
    }

    fn busy(&self, bot: &str, cx: &mut TestAppContext) -> bool {
        self.mode.read_with(cx, |mode, _| {
            mode.page(PROJECT).is_some_and(|page| page.grants.busy(bot))
        })
    }

    fn line(&self, bot: &str, cx: &mut TestAppContext) -> Option<String> {
        self.mode
            .read_with(cx, |mode, _| mode.page(PROJECT)?.grants.lines.get(bot).cloned())
    }

    /// The memory state's admin access as shown; None without a state.
    fn admin(&self, cx: &mut TestAppContext) -> Option<bool> {
        self.mode.read_with(cx, |mode, _| {
            let state = mode.page(PROJECT)?.memory.value.clone()??;
            Some(state.access.admin)
        })
    }

    fn grant_reads(&self) -> usize {
        self.gateway.count(Verb::Get, &grants())
    }
}

#[gpui_kit::test]
fn a_member_never_reads_the_grants(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(false, true), cx);
    assert_eq!(f.grant_reads(), 0);
    assert!(!f.gateway.waits(Verb::Get, nexus_client::bots::BOTS));
    assert_eq!(f.rows(cx), None);
    // Nor can a member write one: nothing is sent.
    f.add_grant("bot_b", cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_b")), 0);
}

#[gpui_kit::test]
fn an_admin_reads_the_grants_once_memory_confirms_it_and_names_each_bot(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.read_memory(cx);
    assert_eq!(f.grant_reads(), 0, "nothing before Memory answers");
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    assert!(f.gateway.waits(Verb::Get, &grants()));
    assert!(f.gateway.waits(Verb::Get, nexus_client::bots::BOTS));
    f.answer(Verb::Get, &grants(), rows(), cx);
    f.answer(Verb::Get, nexus_client::bots::BOTS, org_bots(), cx);
    assert_eq!(
        f.rows(cx),
        Some(vec!["bot_a".to_string(), "bot_gone".into(), "bot_z".into()])
    );
    f.mode.read_with(cx, |mode, _| {
        let grants = &mode.page(PROJECT).unwrap().grants;
        assert_eq!(grants.bot_name("bot_a"), "Shepherd");
        // A bot not in the organization's list shows by its id.
        assert_eq!(grants.bot_name("bot_gone"), "bot_gone");
        let rows = grants.rows.as_ref().unwrap();
        assert_eq!(access_line(&rows[0]), "Can read");
        assert_eq!(access_line(&rows[1]), "Can read and write");
        // Neither flag: no access, never "Can read".
        assert_eq!(access_line(&rows[2]), "No access");
        // Add bot offers only the bot with no grant.
        let addable: Vec<String> = grants.addable().into_iter().map(|bot| bot.id).collect();
        assert_eq!(addable, ["bot_b"]);
    });
    // Each later Memory read that confirms it reads the grants again.
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    assert_eq!(f.grant_reads(), 2);
}

#[gpui_kit::test]
fn a_put_sends_a_fresh_key_the_access_and_no_if_match_then_reads_again(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    let put = f.gateway.last();
    assert_eq!((put.verb, put.path.as_str()), (Verb::Put, grant("bot_a").as_str()));
    assert_eq!(put.body, Some(json!({ "read": true, "write": true })));
    assert!(put.key.as_deref().is_some_and(|key| !key.is_empty()));
    assert_eq!(put.if_match, None, "grants have no version");
    assert!(f.busy("bot_a", cx));
    assert!(!f.busy("bot_z", cx), "busy is per row");
    // A second press while it saves sends nothing.
    f.set_grant("bot_a", false, cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_a")), 1);
    f.answer(Verb::Put, &grant("bot_a"), Ok(json!({ "botId": "bot_a" })), cx);
    assert!(!f.busy("bot_a", cx));
    assert_eq!(f.grant_reads(), 2, "a saved write reads the grants again");

    // Each write has its own key.
    f.answer(Verb::Get, &grants(), rows(), cx);
    f.add_grant("bot_b", cx);
    let add = f.gateway.last();
    assert_eq!(add.body, Some(json!({ "read": true, "write": false })));
    assert_ne!(add.key, put.key);
}

#[gpui_kit::test]
fn a_delete_answered_204_reads_the_grants_again(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.remove_grant("bot_gone", cx);
    let delete = f.gateway.last();
    assert_eq!(
        (delete.verb, delete.path.as_str()),
        (Verb::Delete, grant("bot_gone").as_str())
    );
    assert_eq!(delete.body, None);
    assert!(delete.key.is_some() && delete.if_match.is_none());
    assert!(f.busy("bot_gone", cx));
    f.answer(Verb::Delete, &grant("bot_gone"), Ok(Value::Null), cx);
    assert!(!f.busy("bot_gone", cx));
    assert_eq!(f.grant_reads(), 2);
}

#[gpui_kit::test]
fn a_gateway_without_grants_hides_the_list(cx: &mut TestAppContext) {
    for status in [404, 405] {
        let f = fixture(cx);
        f.read_memory(cx);
        f.answer(Verb::Get, &memory(), state(true, true), cx);
        f.answer(Verb::Get, &grants(), refused(status, "not_found"), cx);
        assert_eq!(f.rows(cx), None, "{status}");
        let unavailable = f
            .mode
            .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.unavailable);
        assert!(unavailable, "{status}");
        assert_eq!(f.admin(cx), Some(true), "the settings still show for an admin");
    }
}

#[gpui_kit::test]
fn a_failed_grants_read_says_why_and_keeps_the_rows(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.mode.update(cx, |mode, cx| mode.load_part(PROJECT, Which::Grants, cx));
    cx.run_until_parked();
    f.answer(Verb::Get, &grants(), refused(500, "internal"), cx);
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
    let error = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().grants.error.clone());
    assert!(error.is_some_and(|line| line.contains("Try again")));
}

#[test]
fn each_refusal_says_why_and_only_a_403_demotes() {
    let refusal = |status: u16, code: &str| grant_refusal(&refused(status, code).unwrap_err());
    for code in ["project_admin_required", "machine_token_scope"] {
        let (line, demoted) = refusal(403, code);
        assert!(line.contains("not allowed") && demoted, "{code}");
    }
    let (line, demoted) = refusal(404, "bot_not_found");
    assert!(line.contains("bot is gone") && !demoted);
    assert!(refusal(404, "project_not_found").0.contains("project is gone"));
    assert!(refusal(409, "project_archived").0.contains("archived"));
    assert_eq!(refusal(500, "internal").0, "Try again.");
    let offline = nexus_client::Error::Transport(nexus_client::Transport::Unreachable("refused".into()));
    assert_eq!(grant_refusal(&offline), ("Nexus Gateway didn't answer.".into(), false));
}

#[gpui_kit::test]
fn a_failed_write_says_why_on_its_row_and_leaves_it_usable(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.answer(Verb::Put, &grant("bot_a"), refused(409, "project_archived"), cx);
    assert!(!f.busy("bot_a", cx));
    let line = f.line("bot_a", cx).expect("the row's line");
    assert!(
        line.starts_with("Access wasn't changed.") && line.contains("archived"),
        "{line}"
    );
    assert_eq!(f.grant_reads(), 1, "a refused write reads nothing again");
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
    // The row still takes a write, which clears its line.
    f.set_grant("bot_a", true, cx);
    assert_eq!(f.gateway.count(Verb::Put, &grant("bot_a")), 2);
    assert_eq!(f.line("bot_a", cx), None);
    // A refused add says the bot wasn't added.
    f.add_grant("bot_b", cx);
    f.answer(Verb::Put, &grant("bot_b"), refused(404, "bot_not_found"), cx);
    assert!(
        f.line("bot_b", cx)
            .is_some_and(|line| line.starts_with("The bot wasn't added."))
    );
}

#[gpui_kit::test]
fn a_403_on_a_write_demotes_and_the_section_says_why(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.remove_grant("bot_a", cx);
    f.answer(
        Verb::Delete,
        &grant("bot_a"),
        refused(403, "project_admin_required"),
        cx,
    );
    assert_eq!(f.rows(cx), None);
    assert_eq!(f.admin(cx), Some(false));
    assert!(!f.busy("bot_a", cx));
    let line = f
        .mode
        .read_with(cx, |mode, _| mode.page(PROJECT).unwrap().memory_writes.line.clone());
    assert!(line.is_some_and(|line| line.contains("not allowed")));
    assert_eq!(f.grant_reads(), 1, "a demotion reads nothing");
}

#[gpui_kit::test]
fn a_failed_memory_refresh_keeps_the_rows_and_reads_no_grants(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), refused(500, "internal"), cx);
    assert_eq!(f.grant_reads(), 1);
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
    assert_eq!(f.admin(cx), Some(true));
}

#[gpui_kit::test]
fn a_memory_403_or_a_member_answer_demotes(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), refused(403, "project_admin_required"), cx);
    assert_eq!(f.rows(cx), None);
    assert_eq!(f.admin(cx), Some(false));

    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(false, true), cx);
    assert_eq!(f.rows(cx), None);
    assert_eq!(f.grant_reads(), 1);
}

/// (a) A Memory read starts; a grants 403 demotes; the read then answers admin: no admin state, no grants read.
#[gpui_kit::test]
fn a_memory_answer_from_before_a_demotion_is_dropped(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    // Memory read A starts while the grants read is on its way.
    f.read_memory(cx);
    f.answer(Verb::Get, &grants(), refused(403, "project_admin_required"), cx);
    assert_eq!(f.admin(cx), Some(false));
    f.answer_late(Verb::Get, &memory(), state(true, true), cx);
    assert_eq!(f.admin(cx), Some(false), "A's admin answer is from before the demotion");
    assert_eq!(f.grant_reads(), 1);
    assert_eq!(f.rows(cx), None);
}

/// (b) A write starts; a demotion; the write answers 200: no reload, no busy row, no rows.
#[gpui_kit::test]
fn a_write_answer_from_before_a_demotion_is_ignored(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(false, true), cx);
    assert!(!f.busy("bot_a", cx), "a demotion clears every busy row");
    f.answer_late(Verb::Put, &grant("bot_a"), Ok(json!({ "botId": "bot_a" })), cx);
    assert!(!f.busy("bot_a", cx));
    assert_eq!(f.grant_reads(), 1, "no reload");
    assert_eq!(f.rows(cx), None);
    assert_eq!(f.line("bot_a", cx), None);
}

/// (c) Memory answers 404 after the grants loaded: the rows go.
#[gpui_kit::test]
fn memory_gone_after_the_grants_loaded_clears_the_rows(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), refused(404, "not_found"), cx);
    assert_eq!(f.rows(cx), None);
    assert_eq!(f.admin(cx), None, "no project memory: no state");
}

/// (d) A fresh Memory read after a demotion that answers admin brings the list back.
#[gpui_kit::test]
fn a_fresh_memory_read_after_a_demotion_restores_the_list(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(false, true), cx);
    assert_eq!(f.rows(cx), None);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    assert_eq!(f.admin(cx), Some(true));
    f.answer(Verb::Get, &grants(), rows(), cx);
    assert_eq!(f.rows(cx).map(|rows| rows.len()), Some(3));
}

/// (e) After a demotion while Memory read A waits, read B starts at once; A answers late and changes nothing.
#[gpui_kit::test]
fn a_demotion_frees_the_memory_read_for_a_fresh_one(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    f.read_memory(cx);
    assert!(f.gateway.waits(Verb::Get, &memory()), "read A waits");
    f.answer(Verb::Get, &grants(), refused(403, "project_admin_required"), cx);
    assert!(!f.gateway.waits(Verb::Get, &memory()), "A stopped with the demotion");
    f.read_memory(cx);
    assert!(f.gateway.waits(Verb::Get, &memory()), "B starts at once");
    assert_eq!(f.gateway.count(Verb::Get, &memory()), 3);
    // A answers late, with memory off: nothing changes.
    f.answer_late(Verb::Get, &memory(), state(true, false), cx);
    let enabled = f.mode.read_with(cx, |mode, _| {
        mode.page(PROJECT)
            .unwrap()
            .memory
            .value
            .clone()
            .unwrap()
            .unwrap()
            .enabled
    });
    assert!(enabled);
    assert_eq!(f.grant_reads(), 1);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    assert_eq!(f.grant_reads(), 2, "B's answer reads the grants");
}

/// (f) W1 starts; a demotion; the person is an admin again; W2 on the same bot starts; W1 answers: W2's row stays busy
/// until W2 answers.
#[gpui_kit::test]
fn a_write_from_before_a_demotion_cannot_free_a_newer_write(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.admin_with_rows(cx);
    f.set_grant("bot_a", true, cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(false, true), cx);
    f.read_memory(cx);
    f.answer(Verb::Get, &memory(), state(true, true), cx);
    f.answer(Verb::Get, &grants(), rows(), cx);
    f.set_grant("bot_a", false, cx);
    assert!(f.busy("bot_a", cx), "W2 saves");
    f.answer_late(Verb::Put, &grant("bot_a"), Ok(json!({ "botId": "bot_a" })), cx);
    assert!(f.busy("bot_a", cx), "W1's answer leaves W2 busy");
    assert_eq!(f.grant_reads(), 2, "W1's answer reads nothing");
    f.answer(Verb::Put, &grant("bot_a"), Ok(json!({ "botId": "bot_a" })), cx);
    assert!(!f.busy("bot_a", cx));
    assert_eq!(f.grant_reads(), 3);
}

/// When Add bot may offer bots, what a write's unknown outcome reads, Retry, the bots' refresh, and each answer guard
/// called directly.
#[path = "project_memory_grants_more_tests.rs"]
mod more;

/// Add bot's own action, and a write whose outcome is unknown checking the list.
#[path = "project_memory_grants_add_tests.rs"]
mod add;
