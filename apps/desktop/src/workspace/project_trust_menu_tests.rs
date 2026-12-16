#![cfg(debug_assertions)]
use super::*;
use crate::code::CodeProject;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::{Runs, Source};
use crate::workspace::{Auth, View};
use core::prelude::v1::test;
use futures::channel::oneshot;
use nexus_workbench::claude_trust::{ClaudeTrust, Found};
use serde_json::Value;
use std::sync::{Arc, Mutex};

const READ: &str = "wb_project_claude_trust";
const SET: &str = "wb_project_claude_trust_set";

struct Request {
    name: &'static str,
    args: Value,
    reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone, Default)]
struct Rpc(Arc<Mutex<Vec<Request>>>);

impl Rpc {
    fn runner(&self) -> Runs {
        let calls = self.0.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (reply, receive) = oneshot::channel();
                // The menu's Memory row reads too (`project_memory_menu.rs`); these tests are about trust.
                if name.starts_with("wb_project_memory_sharing") {
                    reply.send(Ok(json!("shared"))).ok();
                    return receive;
                }
                calls.lock().unwrap().push(Request { name, args, reply });
                receive
            }),
        )
    }

    fn assert_calls(&self, name: &str, ids: &[&str], trusted: Option<bool>) {
        let expected: Vec<_> = ids
            .iter()
            .map(|id| {
                let args = match trusted {
                    Some(trusted) => json!({ "projectId": id, "trusted": trusted }),
                    None => json!({ "projectId": id }),
                };
                (name, args)
            })
            .collect();
        let pending = self.0.lock().unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|request| (request.name, request.args.clone()))
                .collect::<Vec<_>>(),
            expected
        );
    }

    fn answer(&self, id: &str, answer: Result<ClaudeTrust, &str>) {
        let mut pending = self.0.lock().unwrap();
        let index = pending
            .iter()
            .position(|request| request.args["projectId"] == id)
            .expect("request");
        pending
            .remove(index)
            .reply
            .send(answer.map(|trust| json!(trust)).map_err(str::to_string))
            .unwrap();
    }

    fn reads(&self, local: Result<Option<bool>, &str>, remote: Result<Option<bool>, &str>) {
        self.assert_calls(READ, &["local", "remote"], None);
        self.answer("local", local.map(answer));
        self.answer("remote", remote.map(answer));
    }
}

fn answer(trusted: Option<bool>) -> ClaudeTrust {
    ClaudeTrust {
        trusted,
        ..Default::default()
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
        workspace._code_poll = Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = Auth::SignedIn;
        workspace.view = View::Chat;
        workspace.sidebar.open = true;
        workspace.onboarding.leave();
        workspace
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = ["local", "remote"]
            .into_iter()
            .map(|id| CodeProject {
                id: id.into(),
                name: id.into(),
                branch: None,
                pinned: false,
                remotes: vec!["https://github.com/example/repository".into()],
                sessions: Vec::new(),
                machine: (id == "remote").then(|| "build-server".into()),
                added_at: 0,
                empty_workspace: false,
            })
            .collect();
        workspace.servers = vec![crate::machines::ServerView {
            id: "build-server".into(),
            name: "Build server".into(),
            ssh: "build-server".into(),
            status: nexus_remote::machine::Status::Closed,
            busy: 0,
        }];
        cx.notify();
    });
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector)
}

fn install(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, rpc: &Rpc) {
    workspace.update_in(cx, |workspace, _, _| {
        for id in ["local", "remote"] {
            workspace.code_state.run_fixtures.insert(id.into(), rpc.runner());
        }
    });
}

fn open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.toggle_project_menu("local", &["local".into(), "remote".into()], cx);
    });
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let row = drawn(cx, selector).expect("a drawn row");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn trust_and_untrust_follow_archive_and_save_the_returned_state(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    let project = drawn(cx, "project-local").expect("project head");
    cx.simulate_mouse_down(project.center(), MouseButton::Right, Modifiers::none());
    let archive = drawn(cx, "project-archive").expect("Archive while reads are pending");
    assert_eq!(drawn(cx, "project-trust"), None);
    rpc.reads(Ok(Some(true)), Ok(None));

    let trust = drawn(cx, "project-trust").expect("trust action");
    assert!(drawn(cx, "Trust project").is_some());
    assert_eq!(drawn(cx, "project-archive"), Some(archive));
    assert!(trust.top() >= archive.bottom());
    let focused = (0..32).any(|_| {
        cx.update(|window, cx| window.focus_next(cx));
        drawn(cx, "project-trust-focused").is_some()
    });
    assert!(focused, "the trust row takes focus");
    let keystroke = Keystroke::parse("enter").unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    assert_eq!(drawn(cx, "Trust project"), None);
    rpc.assert_calls(SET, &["local", "remote"], Some(true));

    let saved = ClaudeTrust {
        found: Found {
            hooks: 4,
            ..Default::default()
        },
        ..answer(Some(true))
    };
    rpc.answer("local", Ok(saved.clone()));
    rpc.answer("remote", Ok(saved.clone()));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        for id in ["local", "remote"] {
            assert_eq!(workspace.claude_trust.read[id], saved);
        }
    });

    open(&workspace, cx);
    rpc.reads(Ok(Some(true)), Ok(Some(true)));
    let untrust = drawn(cx, "project-trust").expect("untrust action");
    assert!(drawn(cx, "Untrust project").is_some());
    assert!(untrust.top() >= drawn(cx, "project-archive").unwrap().bottom());
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["local", "remote"], Some(false));
    rpc.answer("local", Ok(answer(Some(false))));
    rpc.answer("remote", Ok(answer(Some(false))));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        for id in ["local", "remote"] {
            assert_eq!(workspace.claude_trust.read[id].trusted, Some(false));
        }
    });
}

#[gpui_kit::test]
fn sidebar_search_limits_reads_and_writes_to_the_listed_copies(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    workspace.update_in(cx, |workspace, window, cx| workspace.toggle_project_filter(window, cx));
    cx.simulate_input("local");
    let project = drawn(cx, "project-local").expect("matching project");
    cx.simulate_mouse_down(project.center(), MouseButton::Right, Modifiers::none());
    rpc.assert_calls(READ, &["local"], None);
    rpc.answer("local", Ok(answer(None)));
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["local"], Some(true));
    rpc.answer("local", Ok(answer(Some(true))));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn refused_reads_offer_retry_without_writing_cached_answers(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    workspace.update_in(cx, |workspace, _, _| {
        workspace.claude_trust.read.insert("local".into(), answer(None));
    });
    open(&workspace, cx);
    rpc.reads(Err("Unknown command"), Err("Unknown command"));
    assert!(drawn(cx, "project-archive").is_some());
    assert_eq!(drawn(cx, "project-trust"), None);
    assert!(drawn(cx, "project-trust-retry").is_some());
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.claude_trust.read.contains_key("local"));
    });
    click(cx, "project-trust-retry");
    rpc.assert_calls(READ, &["local", "remote"], None);
    rpc.reads(Ok(None), Ok(None));
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["local", "remote"], Some(true));
    rpc.answer("local", Ok(answer(Some(true))));
    rpc.answer("remote", Ok(answer(Some(true))));
}

#[gpui_kit::test]
fn reopening_during_a_write_disables_the_row_until_the_batch_finishes(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    open(&workspace, cx);
    rpc.reads(Ok(None), Ok(None));
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["local", "remote"], Some(true));
    rpc.answer("local", Ok(answer(Some(true))));
    cx.run_until_parked();

    open(&workspace, cx);
    assert!(drawn(cx, "Saving…").is_some());
    click(cx, "project-trust");
    assert!(drawn(cx, "Saving…").is_some());
    rpc.assert_calls(SET, &["remote"], Some(true));

    rpc.answer("remote", Ok(answer(Some(true))));
    cx.run_until_parked();
    rpc.reads(Ok(Some(true)), Ok(Some(true)));
    assert!(drawn(cx, "Untrust project").is_some());
}

#[gpui_kit::test]
fn a_copy_that_refused_the_read_does_not_get_a_write(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    open(&workspace, cx);
    rpc.reads(Err("Unknown command"), Ok(None));
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["remote"], Some(true));
    rpc.answer("remote", Ok(answer(Some(true))));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| assert!(workspace.composer.state(cx).note.is_none()));
}

#[gpui_kit::test]
fn a_missing_runner_for_an_answered_copy_prevents_every_write(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    open(&workspace, cx);
    rpc.reads(Ok(None), Ok(None));
    workspace.update_in(cx, |workspace, _, _| {
        workspace.code_state.run_fixtures.remove("local");
    });
    click(cx, "project-trust");
    rpc.assert_calls(SET, &[], None);
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.overlay.project_menu().is_none());
        assert_eq!(
            workspace.composer.state(cx).note.as_ref(),
            Some(&workspace.read_only_note())
        );
    });
}

#[gpui_kit::test]
fn a_partial_write_reports_the_total_and_place_after_all_replies(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    open(&workspace, cx);
    rpc.reads(Ok(None), Ok(None));
    click(cx, "project-trust");
    rpc.assert_calls(SET, &["local", "remote"], Some(true));
    rpc.answer("remote", Err("Timed out."));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| assert!(workspace.composer.state(cx).note.is_none()));
    rpc.answer("local", Ok(answer(Some(true))));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.state(cx).note.as_deref(),
            Some("Trusted 1 of 2 copies. Build server did not answer: Timed out.")
        );
        assert_eq!(workspace.claude_trust.read["local"].trusted, Some(true));
        assert_eq!(workspace.claude_trust.read["remote"].trusted, None);
    });
}

#[gpui_kit::test]
fn sidebar_memory_row_opens_its_choices_and_hides_failed_reads(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    let calls = rpc.0.clone();
    let runs = Runs::deferred_source(
        Source::Local {
            data: "fixture-store".into(),
            scope: "fixture-org".into(),
        },
        Arc::new(move |name, args| {
            let (reply, receive) = oneshot::channel();
            if name == READ {
                reply.send(Ok(json!(answer(None)))).ok();
            } else {
                calls.lock().unwrap().push(Request { name, args, reply });
            }
            receive
        }),
    );
    let open_memory = |cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, _, cx| {
            workspace.toggle_project_menu("local", &["local".into()], cx);
        });
    };
    workspace.update_in(cx, |workspace, _, _| {
        workspace.code_state.run_fixtures.insert("local".into(), runs);
    });

    let answer_read = |rpc: &Rpc, reply: Result<Value, String>| {
        assert_eq!(rpc.0.lock().unwrap()[0].name, "wb_project_memory_sharing");
        rpc.0.lock().unwrap().remove(0).reply.send(reply).unwrap();
    };

    // One row with the value; the choices are not in the menu itself.
    open_memory(cx);
    rpc.assert_calls("wb_project_memory_sharing", &["local"], None);
    answer_read(&rpc, Ok(json!("shared")));
    let trust = drawn(cx, "project-trust").expect("Trust");
    let memory = drawn(cx, "project-memory").expect("the Memory row");
    assert!(memory.top() >= trust.bottom(), "Memory follows Trust");
    drawn(cx, "project-memory-value").expect("its value");
    assert_eq!(drawn(cx, "project-memory-off"), None);

    // The row opens the choices in the menu's place, least reach first, the current one marked.
    click(cx, "project-memory");
    assert_eq!(drawn(cx, "project-archive"), None);
    drawn(cx, "project-memory-back").expect("a way back");
    let off = drawn(cx, "project-memory-off").expect("Off");
    let repository = drawn(cx, "project-memory-repository").expect("This repository only");
    let shared = drawn(cx, "project-memory-shared-selected").expect("Shared, chosen");
    assert!(off.top() < repository.top() && repository.top() < shared.top());

    // Back returns to the menu; picking the current choice only closes it.
    click(cx, "project-memory-back");
    drawn(cx, "project-archive").expect("the menu again");
    click(cx, "project-memory");
    click(cx, "project-memory-shared-selected");
    assert!(rpc.0.lock().unwrap().is_empty());
    workspace.read_with(cx, |workspace, _| assert!(workspace.overlay.project_menu().is_none()));

    // Reopened, the menu starts on its rows; another choice saves.
    open_memory(cx);
    answer_read(&rpc, Ok(json!("shared")));
    drawn(cx, "project-archive").expect("the menu's rows");
    click(cx, "project-memory");
    click(cx, "project-memory-off");
    let request = rpc.0.lock().unwrap().remove(0);
    assert_eq!(request.name, "wb_project_memory_sharing_set");
    assert_eq!(request.args, json!({"projectId": "local", "sharing": "off"}));
    request.reply.send(Ok(json!("off"))).unwrap();
    cx.run_until_parked();

    open_memory(cx);
    answer_read(&rpc, Err("Request failed".into()));
    assert_eq!(drawn(cx, "project-memory"), None);
}

/// A Code project's menu has Rename, before Archive. It edits the name in the row; Enter renames the project
/// and its copies, and an unchanged name sends nothing.
#[gpui_kit::test]
fn rename_edits_a_code_projects_name_in_its_row(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let rpc = Rpc::default();
    install(&workspace, cx, &rpc);
    let enter = |cx: &mut VisualTestContext| {
        let keystroke = Keystroke::parse("enter").unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    };
    let rename = |name: &str, cx: &mut VisualTestContext| {
        open(&workspace, cx);
        rpc.0.lock().unwrap().clear();
        let rename = drawn(cx, "project-rename").expect("Rename");
        let archive = drawn(cx, "project-archive").expect("Archive");
        assert!(rename.bottom() <= archive.top(), "Rename comes before Archive");
        click(cx, "project-rename");
        workspace.update_in(cx, |workspace, window, cx| {
            assert!(workspace.overlay.project_menu().is_none(), "the menu closes");
            let renaming = workspace
                .org_scope
                .project_ui
                .renaming
                .as_ref()
                .expect("the name field");
            assert_eq!(renaming.id, "local");
            assert_eq!(renaming.input.read(cx).value(), "local");
            renaming
                .input
                .update(cx, |input, cx| input.set_value(name.to_string(), window, cx));
        });
        enter(cx);
    };

    rename("local", cx);
    assert!(rpc.0.lock().unwrap().is_empty(), "an unchanged name sends nothing");

    rename("  Web app ", cx);
    let sent: Vec<_> = rpc
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|request| (request.name, request.args.clone()))
        .collect();
    assert_eq!(
        sent,
        [
            ("wb_project_rename", json!({ "projectId": "local", "name": "Web app" })),
            ("wb_project_rename", json!({ "projectId": "remote", "name": "Web app" })),
        ]
    );
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.org_scope.project_ui.renaming.is_none())
    });
}
