use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::{AppContext, Entity, TestAppContext};
use nexus_client::bots::{BotKind, BotOwnerKind, BotPauseReason, BotPays, BotRunsOn};
use serde_json::{Value, json};

use super::*;
use crate::bots_rows::NewBot;

/// A Gateway whose answers the test gives, call by call.
#[derive(Default)]
struct FakeGateway {
    sent: RefCell<Vec<(Verb, String, Option<Value>)>>,
    waiting: RefCell<Vec<(String, oneshot::Sender<nexus_client::Result<Value>>)>>,
}

impl FakeGateway {
    fn request(&self, verb: Verb, path: String, body: Option<Value>) -> DetailedRequest {
        let (tx, rx) = oneshot::channel();
        self.sent.borrow_mut().push((verb, path.clone(), body));
        self.waiting.borrow_mut().push((path, tx));
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err(nexus_client::error::Transport::Other("dropped".into()).into()))
        })
    }

    /// Answer the oldest call still waiting on `path`.
    fn answer(&self, path: &str, answer: nexus_client::Result<Value>) {
        let mut waiting = self.waiting.borrow_mut();
        let at = waiting
            .iter()
            .position(|(waits, _)| waits == path)
            .unwrap_or_else(|| panic!("no call waits on {path}"));
        let (_, tx) = waiting.remove(at);
        let _ = tx.send(answer);
    }

    fn paths(&self) -> Vec<String> {
        self.sent.borrow().iter().map(|(_, path, _)| path.clone()).collect()
    }
}

impl BotsGateway for FakeGateway {
    fn read(&self, path: String) -> DetailedRequest {
        self.request(Verb::Get, path, None)
    }

    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, _key: String) -> DetailedRequest {
        self.request(verb, path, body)
    }
}

fn offline() -> nexus_client::Result<Value> {
    Err(nexus_client::error::Transport::Other("offline".into()).into())
}

fn bot(id: &str, kind: &str, name: &str) -> Value {
    json!({
        "id": id, "kind": kind, "name": name, "job": "j", "ownerKind": "person", "agent": "claude",
        "runsOn": "cloud", "projects": [], "skills": [], "connectors": [], "audience": "projects",
        "trust": "ask_first", "limits": { "runsPerHour": 20, "maxWorkers": 2 },
        "grants": { "merge": false, "deploy": false }, "paused": false, "skippedCount": 0,
        "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T00:00:00Z"
    })
}

fn listed() -> Value {
    json!({ "bots": [bot("bot_b", "custom", "zeta"), bot("bot_n", "nexus", "Nexus"), bot("bot_a", "custom", "Alpha")] })
}

struct Fixture {
    bots: Entity<Bots>,
    gateway: Rc<FakeGateway>,
    events: Rc<RefCell<Vec<BotsEvent>>>,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let bots = cx.new(|_| Bots::default());
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| {
        cx.subscribe(&bots, move |_, event: &BotsEvent, _| {
            seen.borrow_mut().push(event.clone())
        })
        .detach()
    });
    Fixture {
        bots,
        gateway: Rc::new(FakeGateway::default()),
        events,
    }
}

impl Fixture {
    fn enter(&self, org: &str, cx: &mut TestAppContext) {
        let gateway = self.gateway.clone() as Rc<dyn BotsGateway>;
        self.bots.update(cx, |bots, cx| bots.enter(org.into(), gateway, cx));
    }

    fn take_events(&self) -> Vec<BotsEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

#[gpui_kit::test]
fn entering_an_organization_lists_its_bots_with_nexus_pinned(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    assert_eq!(f.gateway.paths(), ["/v1/bots"]);
    f.bots.read_with(cx, |bots, _| assert_eq!(bots.list(), &Load::Loading));

    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();

    f.bots.read_with(cx, |bots, _| {
        let rows = bots.sidebar();
        assert_eq!(rows.nexus.map(|bot| bot.id.as_str()), Some("bot_n"));
        let names: Vec<_> = rows.bots.iter().map(|bot| bot.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "zeta"]);
        assert_eq!(bots.status("bot_a"), Some(Status::Idle));
    });
    assert_eq!(f.take_events(), [BotsEvent::Reset, BotsEvent::Listed]);

    // The same organization again reads nothing new.
    f.enter("acme", cx);
    assert_eq!(f.gateway.paths().len(), 1);
}

#[gpui_kit::test]
fn a_failed_first_read_shows_and_a_failed_refresh_keeps_the_list(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", offline());
    cx.run_until_parked();
    f.bots
        .read_with(cx, |bots, _| assert!(matches!(bots.list(), Load::Failed(_))));

    f.bots.update(cx, |bots, cx| bots.refresh(cx));
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.refresh(cx));
    f.bots.read_with(cx, |bots, _| {
        assert!(bots.list().ready().is_some(), "a refresh keeps the list on screen")
    });
    f.gateway.answer("/v1/bots", offline());
    cx.run_until_parked();
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.list().ready().map(Vec::len), Some(3)));
}

#[gpui_kit::test]
fn leaving_drops_the_bots_and_late_answers(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.bots.update(cx, |bots, cx| bots.leave(cx));
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.org(), None);
        assert_eq!(bots.list(), &Load::Idle);
    });
    // The old organization's answer finds its call stopped, and nothing lands.
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| assert_eq!(bots.list(), &Load::Idle));
    assert_eq!(f.take_events(), [BotsEvent::Reset, BotsEvent::Reset]);

    // No gateway: reads do nothing.
    f.bots.update(cx, |bots, cx| bots.load_runs("bot_a", cx));
    assert_eq!(f.gateway.paths(), ["/v1/bots"]);
}

#[gpui_kit::test]
fn another_organization_starts_over(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.enter("globex", cx);
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.org(), Some("globex"));
        assert_eq!(bots.list(), &Load::Loading);
        assert!(bots.bot("bot_a").is_none());
    });
}

#[gpui_kit::test]
fn runs_and_memory_load_per_bot_and_runs_set_the_status(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.take_events();

    f.bots.update(cx, |bots, cx| {
        bots.load_runs("bot_a", cx);
        bots.load_memory("bot_a", cx);
    });
    f.gateway.answer(
        "/v1/bots/bot_a/runs",
        Ok(json!({ "runs": [{ "id": "r1", "botId": "bot_a", "status": "needs_decision", "queuedAt": "t" }] })),
    );
    f.gateway.answer(
        "/v1/bots/bot_a/memory",
        Ok(json!({ "items": [{ "kind": "summary", "level": 1, "fromSeq": 0, "toSeq": 4, "text": "Week one" }] })),
    );
    cx.run_until_parked();

    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.runs("bot_a").ready().map(Vec::len), Some(1));
        assert_eq!(bots.memory("bot_a").ready().map(Vec::len), Some(1));
        assert_eq!(bots.status("bot_a"), Some(Status::NeedsDecision));
        assert_eq!(bots.runs("bot_b"), &Load::Idle);
    });
    let mut events = f.take_events();
    events.sort_by_key(|event| format!("{event:?}"));
    assert_eq!(
        events,
        [BotsEvent::Memory("bot_a".into()), BotsEvent::Runs("bot_a".into())]
    );
}

#[gpui_kit::test]
fn the_new_bot_form_checks_then_sends_and_the_bot_joins_the_list(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.take_events();

    let mut draft = NewBot {
        name: "  ".into(),
        ..Default::default()
    };
    let refused = f.bots.update(cx, |bots, cx| bots.create(&draft, cx));
    assert_eq!(refused, Err(NewBotError::NoName));
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.creating(), &WriteState::Failed(NewBotError::NoName.line().into()))
    });
    assert_eq!(f.gateway.paths().len(), 1, "nothing is sent");

    draft.name = " Triage ".into();
    draft.job = "Sort new issues".into();
    draft.agent = "claude".into();
    f.bots
        .update(cx, |bots, cx| bots.create(&draft, cx))
        .expect("checks out");
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.creating(), &WriteState::Sending));
    let (verb, path, body) = f.gateway.sent.borrow().last().cloned().expect("a call");
    assert_eq!((verb, path.as_str()), (Verb::Post, "/v1/bots"));
    assert_eq!(body.as_ref().and_then(|body| body["name"].as_str()), Some("Triage"));

    f.gateway.answer("/v1/bots", Ok(bot("bot_t", "custom", "Triage")));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.creating(), &WriteState::Idle);
        assert!(bots.bot("bot_t").is_some());
    });
    assert_eq!(f.take_events(), [BotsEvent::Created("bot_t".into())]);
}

#[gpui_kit::test]
fn pause_and_resume_replace_the_bot_and_a_failure_shows(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();

    f.bots.update(cx, |bots, cx| bots.set_paused("bot_a", true, cx));
    let mut paused = bot("bot_a", "custom", "Alpha");
    paused["paused"] = json!(true);
    paused["pausedReason"] = json!("owner");
    f.gateway.answer("/v1/bots/bot_a/pause", Ok(paused));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert_eq!(bots.status("bot_a"), Some(Status::Paused(BotPauseReason::Owner)));
        assert_eq!(bots.toggling("bot_a"), &WriteState::Idle);
    });

    f.bots.update(cx, |bots, cx| bots.set_paused("bot_a", false, cx));
    f.gateway.answer("/v1/bots/bot_a/resume", offline());
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.toggling("bot_a"), WriteState::Failed(_)));
        assert!(
            bots.bot("bot_a").is_some_and(|bot| bot.paused),
            "a failed resume keeps the bot paused"
        );
    });
}

#[test]
fn the_sidebar_pins_nexus_and_orders_the_rest_by_name_then_id() {
    let list = nexus_client::bots::read_list(&json!({ "bots": [
        bot("b2", "custom", "beta"), bot("b1", "custom", "Beta"),
        bot("n", "nexus", "Nexus"), bot("a", "custom", "alpha")
    ]}));
    let rows = sidebar(&list);
    assert_eq!(rows.nexus.map(|bot| bot.kind), Some(BotKind::Nexus));
    let ids: Vec<_> = rows.bots.iter().map(|bot| bot.id.as_str()).collect();
    assert_eq!(ids, ["a", "b1", "b2"]);
    assert_eq!(sidebar(&[]), Sidebar::default());
}

#[test]
fn a_company_bot_never_pays_with_a_plan_and_a_runner_goes_only_with_byoc() {
    let draft = NewBot {
        name: "Ops".into(),
        job: "Watch deploys".into(),
        agent: "codex".into(),
        owner_kind: BotOwnerKind::Company,
        pays: Some(BotPays::Plan),
        runner_id: Some("r1".into()),
        model: Some("  ".into()),
        ..Default::default()
    };
    assert_eq!(draft.request(), Err(NewBotError::CompanyOnPlan));

    let cloud = NewBot {
        pays: Some(BotPays::Credits),
        ..draft.clone()
    }
    .request()
    .expect("checks out");
    assert_eq!((cloud.runner_id, cloud.model), (None, None));

    let byoc = NewBot {
        pays: None,
        runs_on: BotRunsOn::Byoc,
        ..draft
    }
    .request()
    .expect("checks out");
    assert_eq!(byoc.runner_id.as_deref(), Some("r1"));
}

#[test]
fn bots_show_only_with_the_desktop_flag_and_bots_on_for_the_sign_in() {
    use crate::bots_rows::shown;
    // The desktop flag off hides bots whatever Gateway or the client switch say.
    assert!(!shown(false, None, true));
    assert!(!shown(false, Some(true), true));
    // On, Gateway's `features.bots` decides while the client switch is unset.
    assert!(shown(true, None, true));
    assert!(!shown(true, None, false));
    // The client switch overrides Gateway both ways.
    assert!(shown(true, Some(true), false));
    assert!(!shown(true, Some(false), true));
}
