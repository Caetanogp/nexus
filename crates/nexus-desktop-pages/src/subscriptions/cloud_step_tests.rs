//! The cloud approval on a fake: the test plays `claude setup-token`'s events and records what was saved, so no
//! agent runs and no keychain changes.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use core::prelude::v1::test;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAccount, CloudAvailability, GithubAccount};
use nexus_workbench::cloud_approval::{End, Event};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plans::PlanUsage;

use super::cloud_step::{Ops, Step, allowed_note};
use super::{Backend, Load, Plans};

const TOKEN: &str = "sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123";

fn claude(account: Option<&str>, email: &str) -> PlanUsage {
    PlanUsage {
        agent: SessionAgent::Claude,
        account: account.map(Into::into),
        email: Some(email.into()),
        signed_in: true,
        ..nexus_workbench::plans::read_claude(None, &serde_json::json!({}), None)
    }
}

/// The cloud setup a save answers.
fn setup() -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: false,
            hint: None,
            saved_at: None,
        },
        claude_accounts: Vec::new(),
        github: GithubAccount {
            connected: false,
            user: None,
            saved_at: None,
            via: None,
        },
    }
}

#[derive(Default)]
struct Fake {
    /// The approvals started, by plan account, and where their events go.
    started: Rc<RefCell<Vec<(Option<String>, UnboundedSender<Event>)>>>,
    /// What was saved: the plan account, its label, and whether a token came with it.
    saved: Rc<RefCell<Vec<(Option<String>, String, bool)>>>,
    ready: Rc<RefCell<HashSet<Option<String>>>>,
    /// The plan accounts whose approval was removed.
    forgotten: Rc<RefCell<Vec<Option<String>>>>,
    off: bool,
}

impl Fake {
    fn plans(&self, list: Vec<PlanUsage>, cx: &mut TestAppContext) -> Entity<Plans> {
        let (started, saved, ready, off) = (self.started.clone(), self.saved.clone(), self.ready.clone(), self.off);
        let forgotten = self.forgotten.clone();
        let cloud = Ops {
            available: Rc::new(move || !off),
            start: Rc::new(move |account| {
                let (events, receive) = unbounded();
                started.borrow_mut().push((account, events));
                Ok((None, receive))
            }),
            save: Rc::new(move |account, label, token| {
                saved.borrow_mut().push((account, label, token == TOKEN));
                Box::pin(async { Ok(setup()) })
            }),
            ready: Rc::new(move |_| {
                let ready = ready.borrow().clone();
                Box::pin(async move { ready })
            }),
            forget: Rc::new(move |account| {
                forgotten.borrow_mut().push(account);
                Box::pin(async { Ok(None) })
            }),
        };
        let backend = Backend {
            probe: Rc::new(|_| Box::pin(futures::future::pending())),
            remove: Rc::new(|_, _, _| Box::pin(async { Ok(super::Removed { settings: None }) })),
            sign_in: super::sign_in::Ops::inert(),
            cloud,
        };
        cx.new(|_| {
            let mut plans = Plans::with(Rc::new(|_, _| {}), backend);
            plans.plans = Load::Ready(list);
            plans
        })
    }

    fn say(&self, index: usize, event: Event, cx: &mut TestAppContext) {
        self.started.borrow()[index].1.unbounded_send(event).unwrap();
        cx.run_until_parked();
    }
}

fn step(plans: &Entity<Plans>, cx: &mut TestAppContext) -> Option<Step> {
    plans.read_with(cx, |plans, _| {
        plans.cloud.approving.as_ref().map(|each| each.step.clone())
    })
}

#[gpui_kit::test]
fn a_new_claude_account_goes_on_to_its_cloud_approval_and_works_on_cloud_once_approved(cx: &mut TestAppContext) {
    let fake = Fake::default();
    let added = claude(Some("a_7"), "ana@personal.dev");
    let plans = fake.plans(vec![added.clone()], cx);
    plans.update(cx, |plans, cx| plans.after_sign_in(&added, cx));
    cx.run_until_parked();
    assert_eq!(
        fake.started.borrow()[0].0.as_deref(),
        Some("a_7"),
        "approved for that account"
    );
    assert_eq!(step(&plans, cx), Some(Step::Waiting));
    fake.say(0, Event::Link("https://claude.ai/oauth/authorize?x=1".into()), cx);
    plans.read_with(cx, |plans, _| {
        let link = plans.cloud.approving.as_ref().and_then(|each| each.link.clone());
        assert_eq!(link.as_deref(), Some("https://claude.ai/oauth/authorize?x=1"));
    });
    fake.say(0, Event::Approved(TOKEN.into()), cx);
    assert_eq!(
        *fake.saved.borrow(),
        vec![(Some("a_7".into()), "ana@personal.dev".into(), true)]
    );
    plans.read_with(cx, |plans, _| {
        assert!(plans.cloud.approving.is_none(), "the card folds");
        assert!(plans.works_on_cloud(&added));
        assert_eq!(
            plans.cloud.note.as_deref(),
            Some(allowed_note("ana@personal.dev").as_str())
        );
    });
}

#[gpui_kit::test]
fn an_account_that_works_on_cloud_or_a_build_without_cloud_asks_nothing(cx: &mut TestAppContext) {
    let fake = Fake::default();
    fake.ready.borrow_mut().insert(None);
    let own = claude(None, "ana@acme.dev");
    let plans = fake.plans(vec![own.clone()], cx);
    plans.update(cx, |plans, cx| plans.read_cloud(cx));
    cx.run_until_parked();
    plans.update(cx, |plans, cx| plans.after_sign_in(&own, cx));
    cx.run_until_parked();
    assert!(fake.started.borrow().is_empty(), "already approved");

    let off = Fake {
        off: true,
        ..Fake::default()
    };
    let plans = off.plans(vec![own.clone()], cx);
    plans.update(cx, |plans, cx| plans.after_sign_in(&own, cx));
    cx.run_until_parked();
    assert!(off.started.borrow().is_empty(), "no cloud machines here");
    plans.read_with(cx, |plans, _| assert!(!plans.offers_cloud(&own)));
}

#[gpui_kit::test]
fn a_declined_approval_says_why_and_tries_again_on_one_press(cx: &mut TestAppContext) {
    let fake = Fake::default();
    let own = claude(None, "ana@acme.dev");
    let plans = fake.plans(vec![own.clone()], cx);
    plans.update(cx, |plans, cx| plans.allow_on_cloud(&own, false, cx));
    cx.run_until_parked();
    fake.say(0, Event::Ended(End::Failed), cx);
    assert!(matches!(step(&plans, cx), Some(Step::Failed(_))));
    assert!(fake.saved.borrow().is_empty());
    plans.update(cx, |plans, cx| plans.approve_again(cx));
    cx.run_until_parked();
    assert_eq!(fake.started.borrow().len(), 2);
    assert_eq!(step(&plans, cx), Some(Step::Waiting));
    // One at a time: a second "Allow on Cloud" while one waits starts nothing.
    plans.update(cx, |plans, cx| plans.allow_on_cloud(&own, false, cx));
    cx.run_until_parked();
    assert_eq!(fake.started.borrow().len(), 2);
    // Not now: the card goes, and what the closed approval says later changes nothing.
    plans.update(cx, |plans, cx| plans.close_approval(cx));
    fake.say(1, Event::Approved(TOKEN.into()), cx);
    assert_eq!(step(&plans, cx), None);
    assert!(fake.saved.borrow().is_empty());
}

#[gpui_kit::test]
fn removing_an_account_removes_its_cloud_approval(cx: &mut TestAppContext) {
    let fake = Fake::default();
    fake.ready.borrow_mut().insert(Some("a_7".into()));
    let plans = fake.plans(
        vec![
            claude(Some("a_7"), "ana@personal.dev"),
            claude(Some("a_8"), "ana@acme.dev"),
        ],
        cx,
    );
    plans.update(cx, |plans, cx| plans.read_cloud(cx));
    cx.run_until_parked();
    for id in ["a_8", "a_7"] {
        plans.update(cx, |plans, cx| {
            plans.retry_remove(SessionAgent::Claude, Some(id.into()), cx)
        });
        cx.run_until_parked();
    }
    assert_eq!(
        *fake.forgotten.borrow(),
        [Some("a_7".to_string())],
        "only the approved one"
    );
}
