use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::*;
use nexus_workbench::event::{TurnStatus, WbEvent};

use crate::code::Transcript;
use crate::workspace::code_view::CodeView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{View, Workspace};

const SESSION: &str = "nav-test";
const MOD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

/// A window on a loaded, empty Code session (`code_scrollback_tests.rs` uses it too).
pub(in crate::workspace) fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys(crate::key_bindings());
    });
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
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
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        let mut session = crate::workspace::session_keys::tests::session(SESSION);
        session.project_id = "proj".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
    });
    (workspace, cx)
}

/// Five prompts, each answered at length in a turn of its own.
fn five_prompts() -> Transcript {
    prompts(5)
}

/// `count` prompts, each answered at length in a turn of its own.
pub(in crate::workspace) fn prompts(count: usize) -> Transcript {
    let mut events = Vec::new();
    for turn in 0..count {
        events.push(WbEvent::User {
            text: format!("Prompt {turn}"),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        });
        events.push(WbEvent::TurnStart {
            turn_id: format!("turn-{turn}"),
        });
        events.push(WbEvent::Text {
            id: format!("answer-{turn}"),
            text: format!("Answer {turn}.\n\n{}", "A paragraph of the answer.\n\n".repeat(80)),
            parent: None,
        });
        events.push(WbEvent::TurnEnd {
            turn_id: format!("turn-{turn}"),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        });
    }
    Transcript::of(
        events
            .into_iter()
            .enumerate()
            .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, event))
            .collect(),
    )
}

pub(in crate::workspace) fn view(workspace: &mut Workspace) -> &mut CodeView {
    match &mut workspace.view {
        View::Code(view) => view,
        _ => unreachable!("the fixture opens a Code session"),
    }
}

pub(in crate::workspace) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

/// The list's top item, and whether it follows the end.
pub(in crate::workspace) fn place(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (usize, bool) {
    workspace.update(cx, |workspace, _| {
        let view = view(workspace);
        (view.list.logical_scroll_top().item_ix, view.list.is_following_tail())
    })
}

/// The keys act after a click in the transcript, which takes the focus from the message box; while the box has it,
/// Mod+Home is its caret's, and the transcript stays where it is.
#[gpui_kit::test]
fn the_keys_move_the_transcript_after_a_click_in_it(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(five_prompts(), cx);
        cx.notify();
    });
    draw(cx);
    let stops = workspace.update(cx, |workspace, _| super::prompt_stops(view(workspace)));
    assert_eq!(stops.len(), 5, "a stop per prompt: {stops:?}");
    assert_eq!(stops[0], 0);
    assert!(place(&workspace, cx).1, "the session opens at its end");

    workspace.update_in(cx, |workspace, window, cx| workspace.focus_composer(window, cx));
    cx.simulate_keystrokes(&format!("{MOD}-home"));
    draw(cx);
    assert!(place(&workspace, cx).1, "Mod+Home in the message box is the box's");

    let viewport = workspace.update(cx, |workspace, _| view(workspace).list.viewport_bounds());
    cx.simulate_click(viewport.center(), Modifiers::none());
    draw(cx);
    let clicked = cx.update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|context| context.contains("TextView"))
    });
    assert!(clicked, "the click focuses the transcript's text");

    // The text clicked scrolls out of the list here: the keys stay the window's after it.
    cx.simulate_keystrokes(&format!("{MOD}-home"));
    draw(cx);
    assert_eq!(place(&workspace, cx), (0, false), "Mod+Home goes to the top");

    cx.simulate_keystrokes(&format!("{MOD}-alt-down"));
    draw(cx);
    assert_eq!(
        place(&workspace, cx),
        (stops[1], false),
        "Mod+Alt+Down goes to the next prompt"
    );
    let lit = workspace.update(cx, |workspace, _| workspace.jump_lit(stops[1]));
    assert!(lit, "the prompt reached lights up");

    cx.simulate_keystrokes(&format!("{MOD}-alt-down"));
    draw(cx);
    assert_eq!(place(&workspace, cx).0, stops[2]);
    cx.simulate_keystrokes(&format!("{MOD}-alt-up"));
    draw(cx);
    assert_eq!(place(&workspace, cx).0, stops[1], "Mod+Alt+Up goes back a prompt");

    cx.simulate_keystrokes(&format!("{MOD}-end"));
    draw(cx);
    assert!(place(&workspace, cx).1, "Mod+End follows the end again");
}
