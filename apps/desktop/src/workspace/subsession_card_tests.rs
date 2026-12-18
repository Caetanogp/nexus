//! Where each subsession's card is, and the results that update it, read from a parent's transcript; and the card
//! drawn in place of the results fold (headless: the fixture of `session_message_tests.rs`).

#[path = "subsession_card_tests/paging.rs"]
mod paging;

use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::base::{TextSelection, TextSelectionLayer};
use gpui_kit::*;
use nexus_desktop_code_view::nav::Outcome;
use nexus_desktop_code_view::subsession_card::OPENED_WINDOW;
use nexus_workbench::event::{Sender, TurnStatus, WbEvent};
use nexus_workbench::linked::results::{ResultStatus, escape};
use serde_json::json;

use super::{Cards, FINISHED_WINDOW, card};
use crate::code::{Block, Transcript};
use crate::workspace::code_folds::in_run;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{View, Workspace};

fn start(id: &str, child: &str) -> [WbEvent; 2] {
    [
        WbEvent::Tool {
            id: id.into(),
            name: "mcp__nexus_app__start_session".into(),
            input: json!({"agent": "codex", "prompt": "Write the tax-rule tests"}),
            parent: None,
        },
        WbEvent::ToolResult {
            id: id.into(),
            output: json!({"choice": "new", "session_id": child, "status": "starting"}).to_string(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ]
}

fn frame(child: &str, status: &str, text: &str) -> String {
    let text = escape(text);
    format!(
        "<nexus-session-result session=\"{child}\" title=\"Tax-rule tests\" agent=\"codex\" status=\"{status}\" \
         seq=\"7\" branch=\"nexus/tax-a1b2\" base=\"origin/main\" files=\"3\" added=\"212\" removed=\"4\">{text}\
         </nexus-session-result>"
    )
}

fn results(frames: &[String]) -> WbEvent {
    WbEvent::User {
        text: format!(
            "{}\n{}",
            nexus_workbench::linked::results::RESULTS_HEADER,
            frames.join("\n")
        ),
        images: Vec::new(),
        from: Some(Sender::Session {
            thread_id: "t_tax".into(),
            title: "Tax-rule tests".into(),
        }),
        inbox_ids: vec![],
    }
}

fn blocks(events: Vec<WbEvent>) -> Vec<Block> {
    let events = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| (at as i64 + 1, at as i64 + 1, event))
        .collect();
    Transcript::of(events).blocks
}

#[test]
fn a_start_is_its_childs_card_and_the_latest_result_is_kept() {
    let mut events: Vec<WbEvent> = Vec::new();
    events.extend(start("call-1", "t_tax"));
    events.extend(start("call-2", "t_promo"));
    events.push(results(&[frame("t_tax", "failed", "Could not build.")]));
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let blocks = blocks(events);
    let mut cards = Cards::default();
    cards.index_blocks(&blocks);
    assert!(cards.has_card("t_tax"));
    assert!(cards.has_card("t_promo"));
    assert!(!cards.has_card("t_other"));
    let result = cards.results.get("t_tax").expect("its result");
    assert_eq!(result.status, ResultStatus::Completed, "the latest result wins");
    assert_eq!(result.text, "Added 8 tests.");
    assert_eq!(result.branch.as_deref(), Some("nexus/tax-a1b2"));
    // The card is the start's own block, which never folds into a run of work.
    let ix = cards.starts["t_tax"];
    assert!(matches!(&blocks[ix], Block::Tool { name, .. } if name.ends_with("start_session")));
    assert!(!in_run(&blocks[ix]));
}

#[test]
fn every_block_begins_folded_until_the_person_opens_it() {
    let mut events: Vec<WbEvent> = Vec::new();
    events.extend(start("call-1", "t_tax"));
    events.extend(start("call-2", "t_promo"));
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let mut cards = Cards::default();
    cards.index_blocks(&blocks(events));
    assert!(!cards.is_open("t_tax"), "a finished child begins folded");
    assert!(!cards.is_open("t_promo"), "a running child begins folded");
    cards.toggle("t_promo");
    assert!(cards.is_open("t_promo"), "a click opens it");
    assert!(
        cards.open_fold("t_promo").is_some_and(|fold| fold.opened_recently()),
        "and its body fades in"
    );
    assert!(!cards.is_open("t_tax"), "the other stays folded");
    cards.toggle("t_promo");
    assert!(!cards.is_open("t_promo"), "a second click folds it");
}

#[test]
fn a_start_that_made_no_session_keeps_its_row() {
    let events = vec![
        WbEvent::Tool {
            id: "call".into(),
            name: "mcp__nexus_app__start_session".into(),
            input: json!({}),
            parent: None,
        },
        WbEvent::ToolResult {
            id: "call".into(),
            output: json!({"choice": "here", "status": "continue_here"}).to_string(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ];
    let blocks = blocks(events);
    let mut cards = Cards::default();
    cards.index_blocks(&blocks);
    assert!(cards.starts.is_empty());
    assert!(blocks.iter().any(in_run), "Do it here stays a step of the run");
}

fn approval(seq: i64, request_id: &str, rules: &[serde_json::Value]) -> nexus_workbench::event::StoredEvent {
    nexus_workbench::event::StoredEvent {
        thread_id: "t_tax".into(),
        seq,
        at: seq,
        event: WbEvent::Approval {
            request_id: request_id.into(),
            tool_use_id: None,
            tool: "Bash".into(),
            input: json!({"command": "cargo test"}),
            description: None,
            suggestions: rules
                .iter()
                .map(|raw| nexus_workbench::event::PermissionSuggestion {
                    kind: "addRules".into(),
                    label: "rule".into(),
                    raw: raw.clone(),
                })
                .collect(),
            parent: None,
        },
    }
}

#[test]
fn a_childs_request_keeps_the_rule_allow_for_this_session_sends() {
    let mut log = super::ChildLog::new(nexus_workbench::event::SessionAgent::Claude);
    let project = json!({"type": "addRules", "destination": "projectSettings"});
    let session = json!({"type": "addRules", "destination": "session"});
    log.push(&[
        approval(1, "req-session", &[project.clone(), session]),
        approval(2, "req-project", &[project]),
    ]);
    assert_eq!(
        log.for_session.get("req-session"),
        Some(&1),
        "the approval card's own pick"
    );
    assert_eq!(
        log.for_session.get("req-project"),
        None,
        "a rule kept past the session never stands in: no Allow for this session"
    );
}

const PARENT: &str = "parent";

struct TranscriptProbe(Entity<Workspace>);

impl Render for TranscriptProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(TextSelectionLayer).child(self.0.clone())
    }
}

/// A parent session open on `events`, with its finished child `t_tax`.
fn open(cx: &mut TestAppContext, events: Vec<WbEvent>) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, updates) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (probe, cx) = cx.add_window_view(|window, cx| {
        TranscriptProbe(cx.new(|cx| {
            let mut workspace = Workspace::with_machine_source(
                Arc::new(gateway),
                updates,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace.auth = crate::workspace::Auth::SignedIn;
            workspace._code_poll = Task::ready(());
            workspace.runner = None;
            workspace.code = None;
            let mut view = crate::workspace::code_view::new_code_view(PARENT.into(), window, cx);
            view.loaded = true;
            workspace.view = View::Code(view);
            workspace.side.fixture_session(PARENT);
            workspace
        }))
    });
    let workspace = probe.read_with(cx, |probe, _| probe.0.clone());
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        let mut parent = crate::workspace::session_keys::tests::session(PARENT);
        parent.project_id = "proj".into();
        let mut child = crate::workspace::session_keys::tests::session("t_tax");
        child.project_id = "proj".into();
        child.parent = Some(PARENT.into());
        child.title = "Tax-rule tests".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![parent, child],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    show(&workspace, cx, events);
    (workspace, cx)
}

fn show(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, events: Vec<WbEvent>) {
    let events = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| (at as i64 + 1, at as i64 + 1, event))
        .collect();
    show_events(workspace, cx, events);
}

fn show_events(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, events: Vec<(i64, i64, WbEvent)>) {
    workspace.update(cx, |workspace, cx| {
        let View::Code(view) = &mut workspace.view else {
            panic!("expected Code view")
        };
        view.set(Transcript::of(events), cx);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn a_result_stays_open_when_an_earlier_frame_moves_to_a_launch_card(cx: &mut TestAppContext) {
    let raw = "**Second report.**\n\nCopy this body.\n";
    let batch = results(&[
        frame("t_tax", "completed", "First report."),
        frame("t_second", "completed", raw),
        frame("t_third", "completed", "Third report."),
    ]);
    let (workspace, cx) = open(cx, vec![]);
    show_events(&workspace, cx, vec![(3, 3, batch.clone())]);
    click(cx, "session-result-3-1");

    let [tool, output] = start("call-1", "t_tax");
    show_events(&workspace, cx, vec![(1, 1, tool), (2, 2, output), (3, 3, batch)]);
    assert!(cx.debug_bounds("subsession-card-t_tax").is_some());
    assert!(cx.debug_bounds("session-result-3-0").is_none());
    assert!(cx.debug_bounds("session-result-3-2").is_some());
    assert!(cx.debug_bounds("session-result-3-2-body-copy").is_none());
    click(cx, "session-result-3-1-body-copy");
    assert_clipboard(cx, raw);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn assert_clipboard(cx: &mut VisualTestContext, raw: &str) {
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
            Some(raw)
        )
    });
}

#[gpui_kit::test]
fn a_finished_childs_result_shows_on_its_card_not_in_a_fold(cx: &mut TestAppContext) {
    let mut events: Vec<WbEvent> = start("call-1", "t_tax").into();
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let (_, cx) = open(cx, events);
    assert!(
        cx.debug_bounds("subsession-card-t_tax").is_some(),
        "the start's row is the child's card"
    );
    assert!(
        cx.debug_bounds("session-message-3").is_none(),
        "the card shows the result: no results fold"
    );
}

#[gpui_kit::test]
fn a_result_from_a_child_with_no_card_keeps_its_fold(cx: &mut TestAppContext) {
    // `t_tax` is the parent's child, but no start in this transcript made it: nothing else shows its result.
    let raw = "**Added tests**\n\n- Check `a < b`\n- Check `a & b`\n\nTests: all passed.\n";
    let (_, cx) = open(cx, vec![results(&[frame("t_tax", "completed", raw)])]);
    assert!(cx.debug_bounds("subsession-card-t_tax").is_none());
    assert!(
        cx.debug_bounds("session-message-1").is_some(),
        "its result shows in the fold"
    );
    let copy = "session-result-1-0-body-copy";
    assert!(cx.debug_bounds(copy).is_none());
    click(cx, "session-result-1-0");
    click(cx, copy);
    assert_clipboard(cx, raw);
    click(cx, "session-result-1-0");
    assert!(cx.debug_bounds(copy).is_none());
}

#[gpui_kit::test]
fn a_standalone_result_keeps_its_layout_when_the_pop_ends(cx: &mut TestAppContext) {
    let raw = format!("**Report**\n\n{}\n\n**End.**", "[reference]: /synthetic\n".repeat(200));
    assert!(raw.len() > 4096);
    let event = results(&[frame("t_tax", "completed", &raw)]);
    let (workspace, cx) = open(cx, vec![event]);
    let paint_at = |cx: &mut VisualTestContext, at| {
        workspace.update(cx, |workspace, cx| {
            let View::Code(view) = &mut workspace.view else {
                panic!("expected Code view");
            };
            let Some(Block::User { at: stamp, .. }) = view.blocks.first_mut() else {
                panic!("expected the standalone result batch");
            };
            *stamp = at;
            cx.notify();
        });
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };
    paint_at(cx, crate::code::now_ms());
    click(cx, "session-result-1-0");
    paint_at(cx, crate::code::now_ms());
    cx.run_until_parked();
    paint_at(cx, crate::code::now_ms());
    let body = "session-result-1-0-body-text";
    let before = cx.debug_bounds(body).expect("the parsed result body is visible");
    assert!(before.size.height > px(22.));
    paint_at(cx, 1);
    assert_eq!(cx.debug_bounds(body), Some(before));
}

#[gpui_kit::test]
fn a_new_result_updates_an_open_launch_card(cx: &mut TestAppContext) {
    check_result_through_entrance(cx, Entrance::Opening);
}

#[gpui_kit::test]
fn a_result_keeps_selection_when_its_arrival_ends(cx: &mut TestAppContext) {
    check_result_through_entrance(cx, Entrance::Arrival);
}

#[derive(Clone, Copy)]
enum Entrance {
    Opening,
    Arrival,
}

fn set_entrance(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, entrance: Entrance, active: bool) {
    workspace.update(cx, |workspace, cx| {
        let now = crate::code::now_ms();
        let opening = active && matches!(entrance, Entrance::Opening);
        let arrival = active && matches!(entrance, Entrance::Arrival);
        let child = workspace.projects[0]
            .sessions
            .iter_mut()
            .find(|session| session.id == "t_tax")
            .unwrap();
        child.updated_at = if arrival { now } else { now - FINISHED_WINDOW };
        let View::Code(view) = &mut workspace.view else {
            panic!("expected Code view");
        };
        let fold = view.subsessions.folds.get_mut("t_tax").unwrap();
        fold.at = std::time::Instant::now();
        if !opening {
            fold.at -= OPENED_WINDOW;
        }
        assert_eq!(fold.opened_recently(), opening);
        let View::Code(view) = &workspace.view else {
            unreachable!();
        };
        assert_eq!(
            card(workspace, &view.subsessions, "t_tax", crate::code::now_ms()).finished_now,
            arrival
        );
        cx.notify();
    });
}

fn check_result_through_entrance(cx: &mut TestAppContext, entrance: Entrance) {
    let mut events = Vec::new();
    for turn in 0..6 {
        let turn_id = format!("turn-{turn}");
        events.extend([
            WbEvent::User {
                text: format!("Synthetic prompt {turn}"),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
            WbEvent::TurnStart {
                turn_id: turn_id.clone(),
            },
            WbEvent::Text {
                id: format!("answer-{turn}"),
                text: "A line of the earlier answer. ".repeat(60),
                parent: None,
            },
            WbEvent::TurnEnd {
                turn_id,
                status: TurnStatus::Completed,
                cost_usd: None,
                duration_ms: 1000,
                error: None,
                cursor: None,
            },
        ]);
    }
    events.extend(start("call-1", "t_tax"));
    events.push(results(&[frame("t_tax", "completed", "First report.")]));
    let (workspace, cx) = open(cx, events.clone());
    cx.simulate_resize(size(px(640.), px(900.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (list, card_row) = workspace.read_with(cx, |workspace, _| {
        let View::Code(view) = &workspace.view else {
            panic!("expected Code view")
        };
        (view.list.clone(), view.subsessions.starts["t_tax"])
    });
    let paint = |cx: &mut VisualTestContext| {
        workspace.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let show_card_head = |cx: &mut VisualTestContext| {
        list.scroll_to(ListOffset {
            item_ix: card_row,
            offset_in_item: px(0.),
        });
        list.scroll_by(px(-110.));
        paint(cx);
    };
    show_card_head(cx);
    let copy = "subsession-result-t_tax-copy";
    let text = "subsession-result-t_tax-text";
    assert!(cx.debug_bounds(copy).is_none());
    assert!(
        cx.debug_bounds("subsession-card-head-t_tax").is_some(),
        "the card is visible before the update"
    );
    click(cx, "subsession-card-head-t_tax");
    let original = cx.debug_bounds(text).unwrap();

    let raw = format!(
        "**Updated report**\n\n{}\n\nTests: six passed.  \n\n**End of report.**\n",
        "Added a test for the tax rule. ".repeat(150)
    );
    assert!(raw.len() > 4096);
    events.push(results(&[frame("t_tax", "completed", &raw)]));
    show(&workspace, cx, events);

    list.scroll_to(ListOffset {
        item_ix: 0,
        offset_in_item: px(0.),
    });
    paint(cx);
    assert!(
        cx.debug_bounds(copy).is_none(),
        "the launch card at {card_row} left the viewport at {:?}",
        list.logical_scroll_top()
    );
    show_card_head(cx);
    // The first paint can follow the tail while the returning document still has its pre-parse height.
    show_card_head(cx);
    let updated = cx.debug_bounds(text).expect("the expanded result returns");
    assert!(updated.size.height > original.size.height + px(66.));
    assert_eq!(updated.size.width, original.size.width);
    let button = cx.debug_bounds(copy).unwrap();
    cx.simulate_mouse_move(button.center(), None, Modifiers::none());
    click(cx, copy);
    cx.update(|_, cx| {
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert!(
            copied.as_deref() == Some(raw.as_str()),
            "Copy at {button:?} from text at {updated:?} wrote {:?} bytes",
            copied.map(|text| text.len())
        );
    });

    let heading = "subsession-card-head-t_tax";
    let viewport = list.viewport_bounds();
    let visible_header = cx.debug_bounds(heading).expect("the header is visible beside Copy");
    assert!(viewport.contains(&visible_header.center()));

    // Paint the animated body and let its Markdown finish parsing before selecting it.
    let paint_active = |cx: &mut VisualTestContext| {
        set_entrance(&workspace, cx, entrance, true);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        set_entrance(&workspace, cx, entrance, true);
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    paint_active(cx);
    list.scroll_to(ListOffset {
        item_ix: card_row,
        offset_in_item: updated.size.height - px(220.),
    });
    paint_active(cx);
    let body = cx.debug_bounds(text).expect("the last paragraph is in view");
    let start = point(body.left() + px(1.), body.bottom() - px(11.));
    let end = point(body.right() - px(1.), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    set_entrance(&workspace, cx, entrance, true);
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        assert_eq!(TextSelection::selected_text(window, cx).trim(), "End of report.");
    });

    // Check the first expired frame before the async parser can restore a freshly mounted body.
    let selected_body = cx.debug_bounds(text).unwrap();
    let before = cx.debug_bounds(heading).unwrap();
    assert!(before.bottom() < viewport.top());
    set_entrance(&workspace, cx, entrance, false);
    let selected = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        TextSelection::selected_text(window, cx)
    });
    assert_eq!(
        (selected.trim(), cx.debug_bounds(text)),
        ("End of report.", Some(selected_body)),
        "selection and body bounds must survive the first expired frame"
    );

    workspace.update(cx, |workspace, cx| {
        workspace.move_code(
            |view| {
                view.list.pause_following_tail();
                view.list.scroll_to(ListOffset {
                    item_ix: card_row - 1,
                    offset_in_item: px(0.),
                });
                Outcome::Moved
            },
            cx,
        );
    });
    cx.update(|window, _| window.refresh());
    paint(cx);
    let header = cx.debug_bounds(heading).expect("the header returned after scrolling");
    assert!(
        viewport.contains(&header.center()),
        "header {header:?} must be inside transcript {viewport:?}"
    );
    cx.simulate_mouse_move(header.center(), None, Modifiers::none());
    click(cx, heading);
    paint(cx);
    assert!(workspace.read_with(cx, |workspace, _| {
        matches!(&workspace.view, View::Code(view) if !view.subsessions.is_open("t_tax"))
    }));
    assert!(cx.debug_bounds(copy).is_none());
}

#[gpui_kit::test]
fn a_launch_card_shows_test_metadata_when_the_body_lacks_it(cx: &mut TestAppContext) {
    let reported = |body| {
        frame("t_tax", "completed", body).replacen(" removed=\"4\">", " removed=\"4\" tests=\"Tests: six passed.\">", 1)
    };
    let mut events: Vec<_> = start("call-1", "t_tax").into();
    events.push(results(&[reported("Preview of the report.")]));
    let (workspace, cx) = open(cx, events.clone());
    click(cx, "subsession-card-head-t_tax");
    assert!(cx.debug_bounds("subsession-tests").is_some());
    let raw = "Complete report.\n\n- Tests: six passed.\n";
    events.push(results(&[reported(raw)]));
    show(&workspace, cx, events);
    assert!(cx.debug_bounds("subsession-tests").is_none());
    click(cx, "subsession-result-t_tax-copy");
    assert_clipboard(cx, raw);
}
