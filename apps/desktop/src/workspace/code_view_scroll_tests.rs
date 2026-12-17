//! The transcript stays where the reader is while blocks above them change: a sub-agent left running in the background
//! keeps adding steps under its row, above the answer the session wrote since.

use super::*;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use nexus_workbench::event::{TaskStatus, TurnStatus, WbEvent};
use serde_json::json;
use std::sync::Arc;

const SESSION: &str = "scroll-test";

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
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
        // No store read: the test sets the transcript itself.
        workspace._code_poll = Task::ready(());
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    // Register the session after activation's empty overview read so render_code_framed draws the transcript list.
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

fn view(workspace: &mut Workspace) -> &mut CodeView {
    match &mut workspace.view {
        View::Code(view) => view,
        _ => unreachable!("the fixture opens a Code session"),
    }
}

/// A session whose agent started a background review, then wrote twelve answers while the review took `steps` steps.
fn session(steps: usize) -> Transcript {
    session_state(steps, false)
}

fn session_state(steps: usize, finished: bool) -> Transcript {
    let mut events = vec![
        WbEvent::User {
            text: "Review the diff, then go on".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        },
        WbEvent::TurnStart { turn_id: "turn".into() },
        WbEvent::Tool {
            id: "review".into(),
            name: "Agent".into(),
            input: json!({"description": "Review the diff", "prompt": "Review it", "run_in_background": true}),
            parent: None,
        },
        WbEvent::ToolResult {
            id: "review".into(),
            output: "Async agent launched".into(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ];
    for answer in 0..12 {
        events.push(WbEvent::Tool {
            id: format!("read-{answer}"),
            name: "Read".into(),
            input: json!({"file_path": format!("src/part_{answer}.rs")}),
            parent: None,
        });
        events.push(WbEvent::Text {
            id: format!("answer-{answer}"),
            text: format!(
                "Answer {answer}.\n\n{}",
                "A paragraph the reader is reading. ".repeat(40)
            ),
            parent: None,
        });
    }
    for step in 0..steps {
        events.push(WbEvent::Tool {
            id: format!("review-step-{step}"),
            name: "Bash".into(),
            input: json!({"command": format!("cargo test --step {step}")}),
            parent: Some("review".into()),
        });
    }
    if finished {
        events.push(WbEvent::Task {
            task_id: "review-task".into(),
            tool_use_id: Some("review".into()),
            task_type: Some("local_agent".into()),
            agent_type: None,
            status: TaskStatus::Completed,
            description: "Review finished".into(),
            tool_count: Some(steps as u64),
            total_tokens: None,
            duration_ms: Some(1000),
            detail: None,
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

/// Take `transcript` as the store poll does, and draw the window.
fn show(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, transcript: Transcript) {
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(transcript, cx);
        cx.notify();
    });
    draw(cx);
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn answer_at(view: &CodeView, ix: usize) -> Option<String> {
    match view.blocks.get(ix) {
        Some(Block::Text(text)) => text.lines().next().map(str::to_string),
        _ => None,
    }
}

#[gpui_kit::test]
fn background_sub_agent_steps_leave_the_reader_where_they_are(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    show(&workspace, cx, session(1));
    workspace.update(cx, |workspace, _| view(workspace).toggle_agent("review"));
    draw(cx);
    // The reader scrolls up into answer 6, below the review's row.
    let (row, reading) = workspace.update(cx, |workspace, cx| {
        cx.notify();
        let view = view(workspace);
        let row = view.agents["review"].row;
        let reading = (0..view.blocks.len())
            .find(|ix| answer_at(view, *ix).as_deref() == Some("Answer 6."))
            .expect("answer 6 is in the transcript");
        assert!(row < reading, "the review's row is above the answers it ran beside");
        view.list.scroll_to(ListOffset {
            item_ix: reading,
            offset_in_item: px(40.),
        });
        (row, reading)
    });
    draw(cx);
    let before = workspace.update(cx, |workspace, _| view(workspace).list.logical_scroll_top());
    assert_eq!(before.item_ix, reading);
    assert!(before.offset_in_item > px(0.));

    for steps in 2..=4 {
        show(&workspace, cx, session(steps));
        let (top, answer, still_row) = workspace.update(cx, |workspace, _| {
            let view = view(workspace);
            let top = view.list.logical_scroll_top();
            (top, answer_at(view, top.item_ix), view.agents["review"].row)
        });
        assert_eq!(still_row, row, "the review's row does not move");
        assert_eq!(
            answer.as_deref(),
            Some("Answer 6."),
            "after step {steps} the reader is still on answer 6, not at {top:?}"
        );
        assert_eq!(top.offset_in_item, before.offset_in_item, "and at the same line of it");
    }
}

#[gpui_kit::test]
fn running_and_completed_sub_agents_start_collapsed(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    for finished in [false, true] {
        show(&workspace, cx, session_state(2, finished));
        workspace.update(cx, |workspace, _| {
            let view = view(workspace);
            assert_eq!(view.agents["review"].running, !finished);
            assert!(!view.agent_open("review"));
            let body: Vec<_> = view.blocks.iter().filter(|block| !block.path().is_empty()).collect();
            assert!(!body.is_empty(), "the fixture includes the sub-agent's steps");
            assert!(body.iter().all(|block| !view.shows(block)));
        });
    }
}

#[gpui_kit::test]
fn explicit_agent_choices_survive_streaming_refreshes_and_completion(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    show(&workspace, cx, session(1));
    workspace.update(cx, |workspace, _| view(workspace).toggle_agent("review"));
    for finished in [false, true] {
        show(&workspace, cx, session_state(3, finished));
        workspace.update(cx, |workspace, _| {
            let view = view(workspace);
            view.stream_agents(vec![("review".into(), "Checking another file".into())]);
            assert!(view.agent_open("review"));
            assert!(
                view.blocks
                    .iter()
                    .filter(|block| !block.path().is_empty())
                    .all(|block| view.shows(block))
            );
        });
    }
    workspace.update(cx, |workspace, _| view(workspace).toggle_agent("review"));
    show(&workspace, cx, session_state(4, true));
    workspace.update(cx, |workspace, _| assert!(!view(workspace).agent_open("review")));
}

#[gpui_kit::test]
fn nested_agent_rows_open_independently_and_a_closed_parent_hides_the_subtree(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let events = vec![
        json!({"kind":"tool", "id":"outer", "name":"Agent", "input":{"description":"Outer"}, "parent":null}),
        json!({"kind":"tool", "id":"inner", "name":"Agent", "input":{"description":"Inner"}, "parent":"outer"}),
        json!({"kind":"text", "id":"inner-answer", "text":"Nested answer", "parent":"inner"}),
    ];
    show(
        &workspace,
        cx,
        Transcript::of(
            events
                .into_iter()
                .enumerate()
                .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, serde_json::from_value(event).unwrap()))
                .collect(),
        ),
    );
    workspace.update(cx, |workspace, _| {
        let view = view(workspace);
        assert!(!view.agent_open("outer") && !view.agent_open("inner"));
        view.toggle_agent("outer");
        let child = &view.blocks[view.agents["inner"].row];
        assert!(
            view.shows(child),
            "opening the parent exposes the child's collapsed row"
        );
        let answer = view.blocks.iter().position(|block| block.path().len() == 2).unwrap();
        assert!(!view.shows(&view.blocks[answer]));
        view.toggle_agent("inner");
        assert!(view.shows(&view.blocks[answer]));
        view.toggle_agent("outer");
        assert!(!view.shows(&view.blocks[answer]));
        assert!(
            view.agent_open("inner"),
            "closing the parent preserves the child's choice"
        );
    });
}

/// Two collapsed background Explore subagents with a middle answer between them, a closed work-fold card (2+ tools)
/// below them, and a > 4 KiB Markdown answer after the card (past gpui-base's sync-parse cap).
fn two_explore_agents_session(steps_a: usize, steps_b: usize, finished: bool) -> Transcript {
    let mut events = vec![
        WbEvent::User {
            text: "Explore the codebase in parallel".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        },
        WbEvent::TurnStart { turn_id: "turn".into() },
        WbEvent::Tool {
            id: "explore-1".into(),
            name: "Agent".into(),
            input: json!({
                "description": "Explore desktop",
                "subagent_type": "Explore",
                "prompt": "Explore apps/desktop",
                "run_in_background": true
            }),
            parent: None,
        },
        WbEvent::ToolResult {
            id: "explore-1".into(),
            output: "Async agent launched".into(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ];
    for answer in 0..4 {
        events.push(WbEvent::Tool {
            id: format!("mid-read-{answer}"),
            name: "Read".into(),
            input: json!({"file_path": format!("src/mid_{answer}.rs")}),
            parent: None,
        });
        events.push(WbEvent::Text {
            id: format!("mid-{answer}"),
            text: format!(
                "Middle {answer}.\n\n{}",
                "A paragraph between the two subagents. ".repeat(30)
            ),
            parent: None,
        });
    }
    events.push(WbEvent::Tool {
        id: "explore-2".into(),
        name: "Agent".into(),
        input: json!({
            "description": "Explore workbench",
            "subagent_type": "Explore",
            "prompt": "Explore crates/nexus-workbench",
            "run_in_background": true
        }),
        parent: None,
    });
    events.push(WbEvent::ToolResult {
        id: "explore-2".into(),
        output: "Async agent launched".into(),
        images: Vec::new(),
        is_error: false,
        truncated: false,
        parent: None,
    });
    // A closed work-fold card (two consecutive tools) followed by a > 4 KiB Markdown answer.
    events.push(WbEvent::Tool {
        id: "lead-read".into(),
        name: "Read".into(),
        input: json!({"file_path": "apps/desktop/src/workspace/code_view.rs"}),
        parent: None,
    });
    events.push(WbEvent::Tool {
        id: "lead-grep".into(),
        name: "Grep".into(),
        input: json!({"pattern": "render_agent"}),
        parent: None,
    });
    events.push(WbEvent::Text {
        id: "long-answer".into(),
        text: format!(
            "Long answer.\n\n{}",
            "This paragraph repeats until the Markdown block exceeds 4096 bytes for async parsing. ".repeat(70)
        ),
        parent: None,
    });
    for step in 0..steps_a {
        events.push(WbEvent::Tool {
            id: format!("explore-1-step-{step}"),
            name: "Grep".into(),
            input: json!({"pattern": format!("pattern_{step}")}),
            parent: Some("explore-1".into()),
        });
    }
    for step in 0..steps_b {
        events.push(WbEvent::Tool {
            id: format!("explore-2-step-{step}"),
            name: "Read".into(),
            input: json!({"file_path": format!("crates/nexus-workbench/src/f{step}.rs")}),
            parent: Some("explore-2".into()),
        });
    }
    if finished {
        for (task_id, call_id, count) in [
            ("task-1", "explore-1", steps_a as u64),
            ("task-2", "explore-2", steps_b as u64),
        ] {
            events.push(WbEvent::Task {
                task_id: task_id.into(),
                tool_use_id: Some(call_id.into()),
                task_type: Some("local_agent".into()),
                agent_type: Some("Explore".into()),
                status: TaskStatus::Completed,
                description: "Done".into(),
                tool_count: Some(count),
                total_tokens: None,
                duration_ms: Some(1200),
                detail: None,
            });
        }
    }
    Transcript::of(
        events
            .into_iter()
            .enumerate()
            .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, event))
            .collect(),
    )
}

#[gpui_kit::test]
fn two_background_subagents_above_cards_and_long_markdown_keep_transcript_steady(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    show(&workspace, cx, two_explore_agents_session(1, 1, false));
    // Let the initial > 4 KiB background markdown parse finish and paint.
    cx.run_until_parked();
    draw(cx);

    let (long_entity, long_bounds, observers_before) = workspace.update(cx, |workspace, _| {
        let view = view(workspace);
        assert!(view.list.is_following_tail());
        let ix = (0..view.blocks.len())
            .find(|ix| answer_at(view, *ix).as_deref() == Some("Long answer."))
            .expect("long answer present");
        let entity = view.texts[ix].as_ref().expect("long answer parsed").entity_id();
        let bounds = view.list.bounds_for_item(ix).expect("long answer visible at tail");
        assert!(bounds.size.height > px(100.), "long answer has real height: {bounds:?}");
        (entity, bounds, view.cite.observers.len())
    });

    for (steps_a, steps_b, finished) in [(2, 1, false), (3, 3, false), (4, 5, false), (4, 5, true)] {
        show(&workspace, cx, two_explore_agents_session(steps_a, steps_b, finished));
        workspace.update(cx, |workspace, _| {
            let view = view(workspace);
            let ix = (0..view.blocks.len())
                .find(|ix| answer_at(view, *ix).as_deref() == Some("Long answer."))
                .expect("long answer present");
            let entity = view.texts[ix].as_ref().expect("long answer retained").entity_id();
            assert_eq!(entity, long_entity, "TextViewState must survive subagent steps");
            assert_eq!(
                view.cite.observers.len(),
                observers_before,
                "cite observers must not leak across subagent steps"
            );
            for &seq in &view.starts {
                if seq != i64::MAX {
                    assert_eq!(
                        view.fold_motion(seq),
                        None,
                        "subagent progress must not trigger phantom fold animations (seq {seq})"
                    );
                }
            }
            let bounds = view.list.bounds_for_item(ix).expect("long answer still visible");
            assert_eq!(
                bounds, long_bounds,
                "long answer must not collapse or shift on step ({steps_a}, {steps_b}, {finished})"
            );
            assert!(view.list.is_following_tail());
        });
    }

    // Replacing the transcript without the long answer prunes its cite observer instead of leaking it.
    let minimal = Transcript::of(vec![(
        1,
        1,
        WbEvent::User {
            text: "reset".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        },
    )]);
    show(&workspace, cx, minimal);
    workspace.update(cx, |workspace, _| {
        assert_eq!(
            view(workspace).cite.observers.len(),
            0,
            "dropped TextViewState entities must prune their cite observers"
        );
    });
}

#[gpui_kit::test]
fn loading_older_page_merging_into_leading_markdown_keeps_cached_text_entity(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    // Initial window starts partway through a merged text run (seqs 41 and 42).
    let initial = Transcript::of(vec![
        (
            41,
            41,
            WbEvent::Text {
                id: "t-41".into(),
                text: "Second chunk.\n\n".into(),
                parent: None,
            },
        ),
        (
            42,
            42,
            WbEvent::Text {
                id: "t-42".into(),
                text: "Tail paragraph. ".repeat(320),
                parent: None,
            },
        ),
        (
            43,
            43,
            WbEvent::User {
                text: "Follow-up".into(),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
        ),
    ]);
    show(&workspace, cx, initial);
    cx.run_until_parked();
    draw(cx);

    let cached_id = workspace.update(cx, |workspace, _| {
        let view = view(workspace);
        assert_eq!(view.starts[0], 41);
        view.texts[0].as_ref().expect("leading text cached").entity_id()
    });

    // Older page prepends earlier events and merges seq 40 into the leading Text block, shifting its start to 40.
    let expanded = Transcript::of(vec![
        (
            38,
            38,
            WbEvent::User {
                text: "Earlier prompt".into(),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
        ),
        (
            40,
            40,
            WbEvent::Text {
                id: "t-40".into(),
                text: "First chunk.\n\n".into(),
                parent: None,
            },
        ),
        (
            41,
            41,
            WbEvent::Text {
                id: "t-41".into(),
                text: "Second chunk.\n\n".into(),
                parent: None,
            },
        ),
        (
            42,
            42,
            WbEvent::Text {
                id: "t-42".into(),
                text: "Tail paragraph. ".repeat(320),
                parent: None,
            },
        ),
        (
            43,
            43,
            WbEvent::User {
                text: "Follow-up".into(),
                images: Vec::new(),
                from: None,
                inbox_ids: vec![],
            },
        ),
    ]);
    show(&workspace, cx, expanded);
    workspace.update(cx, |workspace, _| {
        let view = view(workspace);
        assert_eq!(view.starts[1], 40);
        let retained_id = view.texts[1]
            .as_ref()
            .expect("join text entity retained across start shift")
            .entity_id();
        assert_eq!(retained_id, cached_id);
    });
}

#[gpui_kit::test]
fn scroll_anchor_between_two_updating_subagents_stays_pinned(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    show(&workspace, cx, two_explore_agents_session(1, 1, false));
    cx.run_until_parked();
    draw(cx);

    let reading = workspace.update(cx, |workspace, cx| {
        cx.notify();
        let view = view(workspace);
        let reading = (0..view.blocks.len())
            .find(|ix| answer_at(view, *ix).as_deref() == Some("Middle 2."))
            .expect("middle answer present");
        let a1 = view.agents["explore-1"].row;
        let a2 = view.agents["explore-2"].row;
        assert!(a1 < reading && reading < a2, "reading sits between both subagents");
        view.list.scroll_to(ListOffset {
            item_ix: reading,
            offset_in_item: px(32.),
        });
        reading
    });
    draw(cx);
    let before = workspace.update(cx, |workspace, _| view(workspace).list.logical_scroll_top());
    assert_eq!(before.item_ix, reading);
    assert_eq!(before.offset_in_item, px(32.));

    // Both explore-1 and explore-2 add steps in the same CodeView::set call.
    for (steps_a, steps_b) in [(2, 2), (4, 3), (5, 5)] {
        show(&workspace, cx, two_explore_agents_session(steps_a, steps_b, false));
        workspace.update(cx, |workspace, _| {
            let view = view(workspace);
            let top = view.list.logical_scroll_top();
            assert_eq!(
                answer_at(view, top.item_ix).as_deref(),
                Some("Middle 2."),
                "scroll anchor between explore-1 and explore-2 drifted to {top:?}"
            );
            assert_eq!(top.offset_in_item, px(32.));
        });
    }
}

/// Six questions, each with a long answer.
fn conversation() -> Transcript {
    let mut events = Vec::new();
    for turn in 0..6 {
        events.push(WbEvent::User {
            text: format!("Question {turn}"),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        });
        events.push(WbEvent::TurnStart {
            turn_id: format!("turn-{turn}"),
        });
        events.push(WbEvent::Text {
            id: format!("answer-{turn}"),
            text: format!("Answer {turn}.\n\n{}", "A paragraph the reader is reading. ".repeat(60)),
            parent: None,
        });
        events.push(WbEvent::TurnEnd {
            turn_id: format!("turn-{turn}"),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 1000,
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

/// The minimap's in-view pill follows the scroll as a web page's scrollbar does: each small scroll moves it a little,
/// not only a scroll that takes a whole message off the screen.
#[gpui_kit::test]
fn the_minimap_pill_follows_each_small_scroll(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    show(&workspace, cx, conversation());
    workspace.update(cx, |workspace, _| {
        view(workspace).list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
    });
    let pill_top = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            draw(cx);
            cx.run_until_parked();
        }
        cx.debug_bounds("minimap-pill").expect("the pill is drawn").origin.y
    };
    let mut last = pill_top(cx);
    for _ in 0..4 {
        // As a wheel scroll does: the list moves and the view draws again.
        workspace.update(cx, |workspace, cx| {
            view(workspace).list.scroll_by(px(40.));
            cx.notify();
        });
        let top = pill_top(cx);
        assert!(top > last, "a 40px scroll moves the pill: {last:?} then {top:?}");
        assert!(
            top - last < px(6.),
            "by a small step, not a message: {last:?} then {top:?}"
        );
        last = top;
    }
}
