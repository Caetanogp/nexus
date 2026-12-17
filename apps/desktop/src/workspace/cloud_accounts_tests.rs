//! A cloud session's accounts: which rows show, and a pick or a fork that waits for the machine to have the account.

use core::prelude::v1::test;
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use nexus_desktop_core::settings::{MachineSetting, Settings};
use nexus_workbench::event::Via;
use serde_json::{Value, json};

use super::*;
use crate::cloud::CloudClaudeAccount;
use crate::workspace::View;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::{Runs, Source};

const ID: &str = "cloud-accounts";
const MACHINE: &str = "box";

type Send = (String, String);

thread_local! {
    /// What the machine answers to an account sent in a test, and what was sent.
    static SENT: RefCell<Option<(Result<(), String>, Vec<Send>)>> = const { RefCell::new(None) };
}

/// [`super::send`]'s answer in a test that set one.
pub(super) fn sent(machine: &str, account: &str) -> Option<Result<(), String>> {
    SENT.with_borrow_mut(|sent| {
        let (answer, all) = sent.as_mut()?;
        all.push((machine.into(), account.into()));
        Some(answer.clone())
    })
}

fn answer_sends(answer: Result<(), String>) {
    SENT.set(Some((answer, Vec::new())));
}

fn all_sent() -> Vec<Send> {
    SENT.with_borrow(|sent| sent.as_ref().map(|(_, all)| all.clone()).unwrap_or_default())
}

fn saved(extras: &[(&str, &str)]) -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: true,
            hint: Some("first…hint".into()),
            saved_at: Some(1),
        },
        claude_accounts: extras
            .iter()
            .map(|(id, label)| CloudClaudeAccount {
                id: (*id).into(),
                label: (*label).into(),
                hint: "more…hint".into(),
                saved_at: 1,
                local: None,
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

fn shown(rows: &[Row]) -> Vec<(&str, bool, Option<Chip>, bool)> {
    rows.iter()
        .map(|row| (row.choice.label.as_str(), row.checked, row.chip, row.offered))
        .collect()
}

#[test]
fn one_account_is_nothing_to_pick_from() {
    assert_eq!(rows(choices(&saved(&[])), None, None), None);
}

#[test]
fn a_waiting_pick_marks_this_turn_and_the_next() {
    let all = || choices(&saved(&[("c_1", "Work")]));
    let still = rows(all(), None, None).expect("two accounts");
    assert_eq!(shown(&still), [(FIRST, true, None, true), ("Work", false, None, true)]);
    let waiting = rows(all(), None, Some("c_1")).expect("two accounts");
    assert_eq!(
        shown(&waiting),
        [
            (FIRST, false, Some(Chip::ThisTurn), true),
            ("Work", true, Some(Chip::NextTurn), true),
        ]
    );
}

#[test]
fn a_machine_made_on_another_account_has_that_one_as_its_own() {
    let ids = |all: Vec<Choice>| -> Vec<(Option<String>, String)> {
        all.into_iter().map(|choice| (choice.id, choice.label)).collect()
    };
    let account = saved(&[("c_1", "Work"), ("c_2", "Spare")]);
    assert_eq!(
        ids(choices_on(&account, "c_2")),
        [
            (None, "Spare".to_string()),
            (Some("c_0".into()), FIRST.into()),
            (Some("c_1".into()), "Work".into()),
        ]
    );
    // Its account was removed, or it has none of its own: the one every machine gets.
    for primary in ["", "c_9"] {
        assert_eq!(choices_on(&account, primary), choices(&account));
    }
}

#[test]
fn an_account_of_another_device_shows_only_while_the_session_is_on_it() {
    let all = || choices(&saved(&[]));
    let on_it = rows(all(), Some("c_9"), Some("c_9")).expect("the saved one and the other");
    assert_eq!(
        shown(&on_it),
        [(FIRST, false, None, true), (ELSEWHERE, true, None, true)]
    );
    // Picked but not running: this computer cannot put it on the machine.
    let picked = rows(all(), None, Some("c_9")).expect("two");
    assert!(!picked[1].offered);
}

type Reply = oneshot::Sender<Result<Value, String>>;

/// The machine's workbench: the turns at once, each change or fork kept.
#[derive(Clone, Default)]
struct Rpc {
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    waiting: Arc<Mutex<Vec<Reply>>>,
}

impl Rpc {
    fn runs(&self) -> Runs {
        let rpc = self.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                match name {
                    "wb_changed_turns" => drop(send.send(Ok(json!([0, 4])))),
                    "wb_thread_events" => drop(send.send(Ok(json!([])))),
                    name => {
                        rpc.calls.lock().unwrap().push((name.to_string(), args));
                        rpc.waiting.lock().unwrap().push(send);
                    }
                }
                receive
            }),
        )
    }

    fn named(&self, name: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(call, _)| call == name)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

fn fixture<'a>(
    cx: &'a mut TestAppContext,
    rpc: &Rpc,
    account: CloudAccount,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = crate::workspace::Auth::SignedIn;
        let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    let runs = rpc.runs();
    workspace.update_in(cx, |workspace, _, _| {
        let mut settings = Settings::default();
        settings.machines.push(MachineSetting {
            id: MACHINE.into(),
            name: "Cloud".into(),
            kind: "cloud".into(),
            ssh: String::new(),
            cloud: None,
        });
        workspace.machine_source.sync(&settings);
        let mut session = crate::workspace::session_keys::tests::session(ID);
        session.machine = Some(MACHINE.into());
        session.agent = nexus_workbench::event::SessionAgent::Claude;
        session.via = Via::Subscription;
        session.has_worktree = true;
        workspace.code_list.archived = vec![session];
        workspace.cloud_ui.account = Some(Ok(account));
        workspace.code_state.run_fixtures.insert(ID.into(), runs);
    });
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

fn onto_work() -> Option<nexus_workbench::ForkSubscription> {
    Some(nexus_workbench::ForkSubscription {
        agent: nexus_workbench::event::SessionAgent::Claude,
        account: Some("c_1".into()),
    })
}

#[gpui_kit::test]
fn a_fork_puts_the_account_on_the_machine_first(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    answer_sends(Ok(()));
    let (workspace, cx) = fixture(cx, &rpc, saved(&[("c_1", "Work")]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.fork_session(ID.into(), None, onto_work(), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(all_sent(), [(MACHINE.to_string(), "c_1".to_string())]);
    let forks = rpc.named("wb_thread_fork");
    assert_eq!(forks.len(), 1);
    assert_eq!(forks[0]["subscription"], json!({ "agent": "claude", "account": "c_1" }));
}

#[gpui_kit::test]
fn a_machine_that_refuses_the_account_makes_no_fork(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    answer_sends(Err("Update the host.".into()));
    let (workspace, cx) = fixture(cx, &rpc, saved(&[("c_1", "Work")]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.fork_session(ID.into(), None, onto_work(), window, cx)
    });
    cx.run_until_parked();
    assert!(rpc.named("wb_thread_fork").is_empty());
    let notice = workspace.read_with(cx, |workspace, cx| {
        workspace.notices.read(cx).current().map(|notice| notice.text.clone())
    });
    assert_eq!(notice.as_deref(), Some("Couldn't fork it: Update the host."));
}

#[gpui_kit::test]
fn a_pick_moves_the_session_only_once_the_machine_has_the_account(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    answer_sends(Err("Update the host.".into()));
    let (workspace, cx) = fixture(cx, &rpc, saved(&[("c_1", "Work")]));
    let pick = |cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| workspace.pick_cloud_account("c_1".into(), cx));
        cx.run_until_parked();
    };
    pick(cx);
    assert!(rpc.named("wb_thread_update").is_empty());
    let note = workspace.read_with(cx, |workspace, cx| workspace.composer.state(cx).note.clone());
    assert_eq!(note.as_deref(), Some("The session keeps its account. Update the host."));

    answer_sends(Ok(()));
    pick(cx);
    let updates = rpc.named("wb_thread_update");
    assert_eq!(updates.len(), 1);
    assert_eq!(
        (&updates[0]["threadId"], &updates[0]["account"]),
        (&json!(ID), &json!("c_1"))
    );
}

#[cfg(debug_assertions)]
#[gpui_kit::test]
fn the_fork_page_lists_the_saved_accounts_or_the_way_to_add_one(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (workspace, cx) = fixture(cx, &rpc, saved(&[("c_1", "Work")]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_session_menu(ID, true, window, cx);
        workspace.open_fork_points(ID.into(), window, cx);
    });
    assert!(drawn(cx, "fork-cloud-account-0"), "the first account");
    assert!(drawn(cx, "fork-cloud-account-1"), "the other one");
    assert!(!drawn(cx, "fork-cloud-account-add"));

    workspace.update(cx, |workspace, cx| {
        workspace.cloud_ui.account = Some(Ok(saved(&[])));
        cx.notify();
    });
    assert!(drawn(cx, "fork-cloud-account-add"));
    assert!(!drawn(cx, "fork-cloud-account-0"));
}
