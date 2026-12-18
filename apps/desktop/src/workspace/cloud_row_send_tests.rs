//! A cloud session's row from the send to its machine's own list, drawn by the real workspace: one row in one place,
//! that says work starts at once, through the wake and the connection, until the session's own state follows.
use core::prelude::v1::test;

use gpui_kit::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};
use nexus_remote::machine::Status as Link;
use nexus_workbench::api::HostInfo;

use crate::cloud::{CloudProgress, CloudStart, CloudState, CloudStep};
use crate::code::cloud_children::tests;
use crate::code::{CodeProject, CodeSession, Status};
use crate::code_run::{CodeEvent, NewSession};
use crate::machines::CloudView;
use crate::session_model::Event;
use crate::workspace::cloud_starts::Starting;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

const REPO: &str = "https://github.com/acme/web";

fn project(id: &str, machine: Option<&str>, mut sessions: Vec<CodeSession>) -> CodeProject {
    for session in &mut sessions {
        session.machine = machine.map(str::to_string);
    }
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: None,
        pinned: false,
        remotes: vec![REPO.into()],
        sessions,
        machine: machine.map(str::to_string),
        added_at: 0,
        empty_workspace: false,
    }
}

/// The project on this computer, with one session.
fn here() -> CodeProject {
    project("web", None, vec![tests::session("here", "web", None)])
}

fn cloud_machine(state: CloudState, status: Link) -> CloudView {
    let mut machine = CloudView {
        status,
        read: false,
        ..tests::machine("cm_1", "cs_1", state)
    };
    machine.info.title = Some("Fix login redirect".into());
    machine.info.repo = Some(REPO.into());
    machine
}

fn waking(error: Option<&str>) -> CloudView {
    let mut machine = cloud_machine(CloudState::Sleeping, Link::Closed);
    machine.progress = Some(CloudProgress {
        machine: "cm_1".into(),
        step: CloudStep::Start,
        detail: None,
        error: error.map(str::to_string),
        code: None,
        wake: false,
    });
    machine
}

fn connected() -> Link {
    Link::Connected {
        host: HostInfo {
            version: "1.0.0".into(),
            protocol: 1,
            machine: "cloud".into(),
            org: None,
            features: Vec::new(),
        },
        update: None,
    }
}

/// [`here`], and one sleeping cloud session on its repository, not read and open.
fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.projects = vec![here()];
        workspace.set_cloud_machines(vec![cloud_machine(CloudState::Sleeping, Link::Closed)]);
        let mut view = crate::workspace::code_view::new_code_view("cs_1".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector)
}

/// Where the session's one row is: under the id it had before its machine was read, or the one it has there.
fn the_row(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let rows: Vec<_> = ["code-cs_1-title", "code-t_1-title"]
        .into_iter()
        .filter_map(|selector| drawn(cx, selector))
        .collect();
    assert_eq!(rows.len(), 1, "one row for the session");
    assert!(drawn(cx, "cloud-skeleton").is_none(), "no grey row beside it");
    rows[0]
}

/// The session's mark, and whether its row is the selected one.
fn mark(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Status, bool) {
    workspace.read_with(cx, |workspace, cx| {
        let keys = ["github.com/acme/web".to_string()];
        let unread = workspace.unread_in(&keys, true, cx).sessions;
        let session = workspace
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&unread)
            .find(|session| session.id != "here")
            .expect("the cloud session");
        (workspace.session_mark(session, cx), workspace.session_open(session))
    })
}

fn set_machine(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, machine: CloudView) {
    workspace.update(cx, |workspace, cx| {
        workspace.cloud_event(Event::Machines(vec![machine]), cx)
    });
}

/// What `submit_code` tells the model when a message goes to the open session.
fn send(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let place = crate::workspace::cloud_outgoing::Place::Transcript;
    workspace.update(cx, |workspace, cx| {
        workspace.sending_to_cloud("cs_1", "m_1".into(), "Fix it".into(), None, place, cx)
    });
}

fn tell(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, event: CodeEvent) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(vec![event], window, cx)
    });
    cx.run_until_parked();
}

/// The machine answers, and the list read has its project with `sessions`: the read lands as the overview's does.
fn list(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, sessions: Vec<CodeSession>) {
    workspace.update(cx, |workspace, cx| {
        workspace.projects = vec![here(), project("cloud-web", Some("cm_1"), sessions)];
        workspace.cloud_listed(cx);
    });
}

fn session(status: nexus_workbench::event::ThreadStatus) -> CodeSession {
    let mut session = tests::session("t_1", "cloud-web", None);
    session.title = "Fix login redirect".into();
    session.acted_at = 1;
    session.activity.status = status;
    session
}

fn idle() -> CodeSession {
    session(nexus_workbench::event::ThreadStatus::Idle)
}

fn running() -> CodeSession {
    session(nexus_workbench::event::ThreadStatus::Running)
}

#[gpui_kit::test]
fn a_send_takes_the_moon_off_the_row_at_once(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    assert!(drawn(cx, "cloud-asleep-cm_1").is_some(), "asleep before the send");
    assert_eq!(mark(&workspace, cx), (Status::Idle, true));
    the_row(cx);
    send(&workspace, cx);
    the_row(cx);
    assert!(
        drawn(cx, "cloud-asleep-cm_1").is_none(),
        "no moon once the message is taken"
    );
    assert_eq!(mark(&workspace, cx), (Status::Running, true));
}

#[gpui_kit::test]
fn the_row_works_in_one_place_from_the_send_until_its_own_state_follows(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    send(&workspace, cx);
    let start = the_row(cx);
    for machine in [
        waking(None),
        cloud_machine(CloudState::Starting, Link::Closed),
        cloud_machine(CloudState::Ready, Link::Connecting { attempt: 1 }),
        cloud_machine(CloudState::Ready, connected()),
    ] {
        let step = format!("{:?} {:?}", machine.info.state, machine.status);
        set_machine(&workspace, cx, machine);
        assert_eq!(the_row(cx).origin, start.origin, "{step}");
        assert_eq!(mark(&workspace, cx), (Status::Running, true), "{step}");
        assert!(drawn(cx, "cloud-asleep-cm_1").is_none(), "{step}");
    }
    // Its machine's project is listed before its session: the row stays.
    list(&workspace, cx, Vec::new());
    assert_eq!(the_row(cx).origin, start.origin);
    // The session is listed before the machine answered the send: it still works.
    list(&workspace, cx, vec![idle()]);
    assert_eq!(the_row(cx).origin, start.origin, "its own row takes the same place");
    assert_eq!(mark(&workspace, cx), (Status::Running, true));
    // The machine took it, and the turn runs, then ends: the session's own state, as on this computer.
    let sent = CodeEvent::Sent {
        thread_id: "cs_1".into(),
        message_id: "m_1".into(),
    };
    tell(&workspace, cx, sent);
    list(&workspace, cx, vec![running()]);
    assert_eq!(mark(&workspace, cx), (Status::Running, true));
    assert!(workspace.read_with(cx, |workspace, _| !workspace.cloud_delivering("cs_1")));
    list(&workspace, cx, vec![idle()]);
    assert_eq!(mark(&workspace, cx), (Status::Idle, true));
    assert_eq!(the_row(cx).origin, start.origin);
}

/// A session started on another device opened by Gateway's id. Its history was asked for by that id ("Its messages
/// show here once you send one"), its machine's page too once it woke ("Nothing in this session yet"), and the send
/// went by it ("session not found: cs_…"), though the machine listed the session by its own id.
#[gpui_kit::test]
fn a_session_opened_by_gateways_id_reads_and_sends_only_by_its_own(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let reading = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.read_code_transcript(cx);
            matches!(&workspace.view, View::Code(view) if view.reading.is_some())
        })
    };
    let routed = |workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.session_key(id).route().is_some())
    };
    assert!(!routed(&workspace, "cs_1", cx));
    assert!(!reading(&workspace, cx), "nothing is read by Gateway's id");

    // The machine lists the session: the list read alone moves the open view to its own id, which reads and sends.
    list(&workspace, cx, vec![idle()]);
    let open = workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.id.clone(),
        _ => String::new(),
    });
    assert_eq!(open, "t_1");
    assert!(routed(&workspace, "t_1", cx));
}

/// A rename by Gateway's id went to the machine as `cs_…`, which has no such session, before the machine listed it.
#[gpui_kit::test]
fn a_change_waits_until_a_machine_routes_the_session(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let seen = calls.clone();
    let runs = crate::workspace::runs::Runs::deferred(
        "cm_1",
        std::sync::Arc::new(move |_, args| {
            // Only the rename: the list read also reads the machine's sessions.
            if args.get("title").is_some() {
                seen.lock().expect("calls").push(args);
            }
            let (answer, answered) = futures::channel::oneshot::channel();
            drop(answer.send(Ok(serde_json::Value::Null)));
            answered
        }),
    );
    let rename = |workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let args = nexus_workbench::api::UpdateArgs {
                thread_id: id.into(),
                title: Some("Fix the login redirect".into()),
                ..Default::default()
            };
            workspace.change_session(args, cx);
        });
        cx.run_until_parked();
    };
    workspace.update(cx, |workspace, _| {
        for id in ["cs_1", "t_1"] {
            workspace.code_state.run_fixtures.insert(id.into(), runs.clone());
        }
    });
    rename(&workspace, "cs_1", cx);
    assert!(calls.lock().expect("calls").is_empty(), "no session is named cs_1");
    // The machine lists it, and the row goes by its own id: the change goes there.
    list(&workspace, cx, vec![idle()]);
    rename(&workspace, "t_1", cx);
    let sent = calls.lock().expect("calls").clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["threadId"], "t_1");
}

#[gpui_kit::test]
fn a_send_that_fails_puts_the_row_back_to_what_is_true(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    send(&workspace, cx);
    assert_eq!(mark(&workspace, cx).0, Status::Running);
    tell(
        &workspace,
        cx,
        CodeEvent::Unsent {
            thread_id: "cs_1".into(),
            message_id: Some("m_1".into()),
            text: "hi".into(),
            attachments: Default::default(),
            error: "No answer.".into(),
        },
    );
    assert_eq!(mark(&workspace, cx).0, Status::Idle);
    assert!(drawn(cx, "cloud-asleep-cm_1").is_some(), "asleep again");
    // A wake that fails shows as failed, and lets go of the message.
    send(&workspace, cx);
    set_machine(&workspace, cx, waking(Some("The provider said no.")));
    assert_eq!(mark(&workspace, cx).0, Status::Failed);
    set_machine(&workspace, cx, cloud_machine(CloudState::Sleeping, Link::Closed));
    assert_eq!(mark(&workspace, cx).0, Status::Idle, "nothing is on its way");
}

#[gpui_kit::test]
fn a_new_cloud_session_has_its_row_before_gateway_made_its_machine(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let draft = workspace.update_in(cx, |workspace, window, cx| {
        workspace.set_cloud_machines(Vec::new());
        let new = NewSession {
            review: None,
            base: None,
            project_id: String::new(),
            agent: nexus_workbench::event::SessionAgent::Claude,
            model: None,
            permission_mode: "default".into(),
            effort: None,
            via: nexus_workbench::event::Via::Nexus,
            provider: None,
            worktree: false,
            text: "Fix login redirect".into(),
            attachments: Default::default(),
        };
        let start = CloudStart {
            request_id: "r".into(),
            repo: REPO.into(),
            new: new.clone(),
            waiting: Default::default(),
            run: crate::cloud::run_of(REPO),
            memory: None,
            account: None,
        };
        let mut view = crate::workspace::code_view::pending_code_view(new, window, cx);
        view.pending.as_mut().expect("a draft").cloud = Some(start.clone());
        let draft = view.id.clone();
        workspace.cloud_ui.starts.add(Starting {
            draft: draft.clone(),
            start,
            home: None,
            since: std::time::Instant::now(),
            failed: None,
        });
        workspace.view = View::Code(view);
        cx.notify();
        draft
    });
    assert_eq!(mark(&workspace, cx), (Status::Running, true), "at once, and selected");
    let selector: &'static str = Box::leak(format!("code-{draft}-title").into_boxed_str());
    assert!(drawn(cx, selector).is_some(), "its row, with nothing from Gateway yet");
    // Made: its machine answers, but the list has only the machine's project so far.
    workspace.update(cx, |workspace, cx| {
        let mut machine = cloud_machine(CloudState::Ready, connected());
        machine.info.thread_id = Some("t_1".into());
        workspace.set_cloud_machines(vec![machine]);
        workspace.cloud_ui.starts.take(&draft);
        workspace.started_in_cloud("t_1", cx);
        assert!(workspace.pending_created(&draft, "t_1", cx));
    });
    list(&workspace, cx, Vec::new());
    assert!(drawn(cx, selector).is_none(), "the draft's row is the session's now");
    let made = the_row(cx);
    assert_eq!(mark(&workspace, cx), (Status::Running, true));
    list(&workspace, cx, vec![running()]);
    assert_eq!(mark(&workspace, cx), (Status::Running, true));
    assert_eq!(the_row(cx).origin, made.origin);
}

fn moon_slot(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    drawn(cx, "session-mark-slot-cs_1").expect("the asleep row's slot")
}

#[gpui_kit::test]
fn every_row_ends_its_mark_in_the_same_slot(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    // At rest, the local row ends in its agent's logo: on the moon's centre in the asleep row.
    let logo = drawn(cx, "session-agent-here").expect("the local row's logo");
    let moon = drawn(cx, "cloud-asleep-cm_1").expect("the moon");
    assert_eq!(
        logo.center().x,
        moon.center().x,
        "the logo and the moon end in one column"
    );
    assert_eq!(logo.size, moon_slot(cx).size, "the logo has the slot's box");
    // The session on this computer works.
    workspace.update(cx, |workspace, cx| {
        let mut project = here();
        project.sessions[0].activity.status = nexus_workbench::event::ThreadStatus::Running;
        workspace.projects = vec![project];
        cx.notify();
    });
    let local = drawn(cx, "session-mark-slot-here").expect("the local row's slot");
    // The cloud session sleeps: its moon takes the slot, centred in it.
    let asleep = drawn(cx, "session-mark-slot-cs_1").expect("the asleep row's slot");
    let moon = drawn(cx, "cloud-asleep-cm_1").expect("the moon");
    assert_eq!(asleep.origin.x, local.origin.x, "same column");
    assert_eq!(asleep.size, local.size, "same size");
    assert_eq!(
        moon.center(),
        asleep.center(),
        "the moon sits in the middle of the slot"
    );
    // A message goes to it: the working mark takes the same slot.
    send(&workspace, cx);
    let working = drawn(cx, "session-mark-slot-cs_1").expect("the working row's slot");
    assert_eq!(working, asleep);
}

#[gpui_kit::test]
fn the_hover_card_says_the_machine_s_part_in_words(cx: &mut TestAppContext) {
    let (_, cx) = fixture(cx);
    let row = the_row(cx);
    cx.simulate_mouse_move(row.center(), None, gpui_kit::Modifiers::none());
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    assert!(drawn(cx, "session-peek-card").is_some());
    assert!(drawn(cx, "session-peek-machine").is_some(), "asleep, in words");
}
