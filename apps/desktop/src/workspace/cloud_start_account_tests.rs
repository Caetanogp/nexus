//! A cloud start runs on the account new sessions here start on, and an account with no approval yet holds the message
//! until the person approves it. Claude Code and the keychain are a fake's.
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use core::prelude::v1::test;
use futures::channel::mpsc::{self, UnboundedSender};
use gpui_kit::{Task, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use nexus_workbench::cloud_approval::{End, Event};
use nexus_workbench::plans::PlanUsage;
use test_backend::BackendFixture;

use super::*;
use crate::cloud::CloudClaudeAccount;
use crate::pages::subscriptions::cloud_step::Ops;
use crate::workspace::Auth;
use crate::workspace::cloud_view::set_cloud_for_test;
use crate::workspace::machine_source::MachineSource;

const TEXT: &str = "Fix the flaky login test";

/// The cloud setup with the main approval or not, and one extra per plan account in `locals`: `c_1`, `c_2`…
fn setup(main: bool, locals: &[Option<&str>]) -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: main,
            hint: None,
            saved_at: None,
        },
        claude_accounts: (1..)
            .zip(locals)
            .map(|(at, local)| CloudClaudeAccount {
                id: format!("c_{at}"),
                label: "Claude".into(),
                hint: "hint".into(),
                saved_at: 1,
                local: local.map(Into::into),
            })
            .collect(),
        github: GithubAccount {
            connected: true,
            user: None,
            saved_at: None,
            via: Some("connector".into()),
        },
    }
}

fn plan(account: Option<&str>, active: bool) -> PlanUsage {
    PlanUsage {
        signed_in: true,
        active,
        email: Some("ana@personal.dev".into()),
        ..PlanUsage::signed_out(SessionAgent::Claude, account.map(Into::into))
    }
}

fn ready(id: Option<&str>) -> StartOn {
    StartOn::Ready(id.map(Into::into))
}

#[test]
fn a_cloud_start_runs_on_the_active_account_or_asks_for_it() {
    let on = |saved: &CloudAccount, plans: Vec<PlanUsage>| resolve(saved, Some(&Ok(plans)), false);
    let both = || vec![plan(None, false), plan(Some("a_7"), true)];
    assert_eq!(on(&setup(true, &[Some("a_7")]), both()), ready(Some("c_1")));
    // The main approval is another account's: it never stands in for the active one.
    let ask = |account: Option<&str>| StartOn::Ask {
        account: account.map(Into::into),
        email: Some("ana@personal.dev".into()),
    };
    assert_eq!(on(&setup(true, &[Some("a_8")]), both()), ask(Some("a_7")));
    assert_eq!(on(&setup(true, &[]), vec![plan(None, true)]), ready(None));
    assert_eq!(on(&setup(false, &[Some("a_7")]), vec![plan(None, true)]), ask(None));
}

#[test]
fn with_no_claude_account_here_an_approval_saved_before_still_starts_it() {
    let none = Ok(Vec::new());
    assert_eq!(resolve(&setup(true, &[None]), Some(&none), false), ready(None));
    assert_eq!(resolve(&setup(false, &[None]), Some(&none), false), ready(Some("c_1")));
    assert_eq!(resolve(&setup(false, &[]), Some(&none), false), StartOn::Missing);
    assert_eq!(resolve(&setup(true, &[]), Some(&Err("no".into())), false), ready(None));
    // Not read yet: which account is active is not known, so none is picked for the person.
    assert_eq!(resolve(&setup(true, &[]), None, false), StartOn::Reading);
    assert_eq!(resolve(&setup(true, &[]), Some(&none), true), StartOn::Reading);
}

type Started = Rc<RefCell<Vec<(Option<String>, UnboundedSender<Event>)>>>;

/// New session on Cloud with no project, [`TEXT`] typed, plan account `a_7` active and no approval for it.
fn new_session(cx: &mut TestAppContext) -> (Entity<Workspace>, Started, &mut VisualTestContext) {
    let (workspace, started, cx) = empty_session(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |text, cx| text.set_value(TEXT, window, cx));
        assert!(!workspace.start_cloud(TEXT.into(), window, cx), "held, not sent");
    });
    (workspace, started, cx)
}

/// [`new_session`] with nothing typed and nothing sent.
fn empty_session(cx: &mut TestAppContext) -> (Entity<Workspace>, Started, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let _agents = crate::code_run::fixture_agents(Vec::new());
    set_cloud_for_test(true);
    let started = Started::default();
    let starts = started.clone();
    let ops = Ops {
        available: Rc::new(|| true),
        start: Rc::new(move |account| {
            let (events, receive) = mpsc::unbounded();
            starts.borrow_mut().push((account, events));
            Ok((None, receive))
        }),
        save: Rc::new(|_, _, _| Box::pin(async { Ok(setup(true, &[Some("a_7")])) })),
        ready: Rc::new(|_| Box::pin(async { HashSet::new() })),
        forget: Rc::new(|_| Box::pin(async { Ok(None) })),
    };
    cx.update(|cx| crate::pages::subscriptions::fixture_cloud_backend(ops, cx));
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(backend, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        workspace.set_view(View::NewCode, cx);
        workspace.code_form.agent = SessionAgent::Claude;
        workspace.code_form.access = Some(crate::code_run::AgentAccess {
            subscriptions: true,
            answer: None,
        });
        workspace.code_form.set_via(Some(Via::Subscription));
        workspace.code_form.plain = true;
        workspace.cloud_ui.on = true;
        workspace.cloud_ui.account = Some(Ok(setup(true, &[])));
        workspace
            .plan_probe
            .set_reading(Some(Ok(vec![plan(None, false), plan(Some("a_7"), true)])));
    });
    (workspace, started, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

fn text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| workspace.composer.text.read(cx).value().to_string())
}

#[gpui_kit::test]
fn sending_asks_for_the_active_accounts_approval_then_starts_on_it(cx: &mut TestAppContext) {
    let (workspace, started, cx) = new_session(cx);
    assert!(drawn(cx, "cloud-approve-card"));
    assert!(!drawn(cx, "composer-input"), "the card stands in the composer's place");
    assert_eq!(text(&workspace, cx), TEXT);
    let events = {
        let started = started.borrow();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0.as_deref(), Some("a_7"));
        started[0].1.clone()
    };

    events.unbounded_send(Event::Approved("a token".into())).unwrap();
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.cloud_ui.approval.is_none());
        let View::Code(view) = &workspace.view else {
            panic!("the message went out");
        };
        let start = view.pending.as_ref().and_then(|pending| pending.cloud.as_ref());
        let start = start.expect("a cloud start");
        assert_eq!(start.account.as_deref(), Some("c_1"), "on the account just approved");
        assert_eq!(start.new.text, TEXT);
    });
    assert_eq!(started.borrow().len(), 1, "asked once");
}

/// Set up on an account not allowed on Cloud yet asks for its approval at once. The row waits in the plan chip's menu,
/// so no card covers the composer. With nothing typed, the approval sends nothing, and the next start runs on it.
#[gpui_kit::test]
fn set_up_allows_an_account_on_cloud_and_sends_nothing(cx: &mut TestAppContext) {
    let (workspace, started, cx) = empty_session(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let plans = workspace.plan_probe.plans().expect("read").to_vec();
        let not_yet = plans.iter().find(|plan| plan.account.as_deref() == Some("a_7"));
        super::super::cloud_ready::set_up(workspace, not_yet.expect("signed in"), window, cx);
    });
    cx.run_until_parked();
    assert!(!drawn(cx, "cloud-approve-card"));
    assert!(drawn(cx, "composer-input"), "the composer stays");
    let events = {
        let started = started.borrow();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0.as_deref(), Some("a_7"));
        started[0].1.clone()
    };

    events.unbounded_send(Event::Approved("a token".into())).unwrap();
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.cloud_ui.approval.is_none());
        assert!(matches!(workspace.view, View::NewCode), "nothing was sent");
        assert_eq!(
            resolve(
                workspace.cloud_ui.account.as_ref().unwrap().as_ref().unwrap(),
                workspace.plan_probe.local_reading(),
                false,
            ),
            ready(Some("c_1")),
            "the next start runs on the account just allowed"
        );
    });
}

#[gpui_kit::test]
fn a_declined_approval_sends_nothing_and_can_be_tried_again_or_left(cx: &mut TestAppContext) {
    let (workspace, started, cx) = new_session(cx);
    started.borrow()[0].1.unbounded_send(Event::Ended(End::Failed)).unwrap();
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(matches!(workspace.view, View::NewCode));
        let held = workspace.cloud_ui.approval.as_ref().expect("the card stays");
        assert!(matches!(held.approval.read(cx).approving.step, Step::Failed(_)));
        held.approval.clone().update(cx, |approval, cx| approval.again(cx));
    });
    cx.run_until_parked();
    assert_eq!(started.borrow().len(), 2);

    // Run on this computer: the approval goes, the words stay.
    workspace.update(cx, |workspace, cx| workspace.leave_cloud(cx));
    assert!(!drawn(cx, "cloud-approve-card"));
    assert_eq!(text(&workspace, cx), TEXT);
    let late = started.borrow()[1].1.clone();
    let _ = late.unbounded_send(Event::Approved("a token".into()));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert!(matches!(workspace.view, View::NewCode)));
}
