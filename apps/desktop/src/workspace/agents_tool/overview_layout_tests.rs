//! Headless: the Overview tab's layout. A quiet session shows its lead and a note, never "Nothing open". A waiting
//! agent gets a card on top. Many background commands fold under "N more", and the keys skip the folded ones.
use super::*;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::side_pane::Tool;
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, VisualTestContext};

const ID: &str = "overview-layout";

fn overview(events: Vec<WbEvent>, cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // The sections fold on the wall clock (`motion::reveal`): reduced motion lands each fold in one frame.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, arrive) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            arrive,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = crate::workspace::Auth::SignedIn;
        let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(ID);
        let events: Vec<StoredEvent> = events
            .into_iter()
            .enumerate()
            .map(|(seq, event)| StoredEvent {
                thread_id: ID.into(),
                seq: seq as i64 + 1,
                at: seq as i64 + 1,
                event,
            })
            .collect();
        let mut state = AgentsTool::resting(ID.into(), cx);
        state.crew = Some(crew_fold::fold_crew(&events, SessionAgent::Claude));
        state.events = Arc::new(events);
        workspace.side.agents = Some(state);
        workspace.side.open = true;
        workspace.side.select_tool(Tool::Agents);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx)
}

fn agent(id: &str, description: &str) -> WbEvent {
    WbEvent::Tool {
        id: id.into(),
        name: "Agent".into(),
        input: json!({"description": description}),
        parent: None,
    }
}

fn command(id: &str, line: &str) -> WbEvent {
    WbEvent::Tool {
        id: id.into(),
        name: "Bash".into(),
        input: json!({"command": line, "run_in_background": true}),
        parent: None,
    }
}

fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The ids of the live background commands, in the order the tab lists them.
fn command_ids(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, _| {
        let state = workspace.side.agents.as_ref().unwrap();
        let crew = state.crew.as_ref().unwrap();
        let rows = model::folded_rows(crew, false, None, &state.collapsed);
        rows.commands.iter().map(|node| node.id.clone()).collect()
    })
}

#[gpui_kit::test]
fn a_quiet_session_shows_its_lead_and_a_note_not_nothing_open(cx: &mut TestAppContext) {
    let (_, cx) = overview(Vec::new(), cx);
    assert!(cx.debug_bounds("nothing-open").is_none(), "the tool list is gone");
    assert!(
        cx.debug_bounds("agents-alone").is_some(),
        "the lead works alone: the note says what will show here"
    );
    assert!(cx.debug_bounds("needs-you").is_none());
    assert!(cx.debug_bounds("background-commands").is_none());
}

/// The session's summary, with its context read, as the host reports it.
fn summary() -> ThreadSummary {
    serde_json::from_value(json!({
        "id": ID, "projectId": "p", "title": "Overview", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "subscription", "status": "idle", "costUsd": 1.5,
        "nexusSessions": [], "createdAt": 100, "updatedAt": 100, "archived": false,
        "contextTokens": 120000, "contextWindow": 1000000
    }))
    .expect("session summary")
}

#[gpui_kit::test]
fn the_facts_sit_in_a_dock_pinned_under_the_agents(cx: &mut TestAppContext) {
    let events = (0..12)
        .map(|ix| agent(&format!("a{ix}"), &format!("Task {ix}")))
        .collect();
    let (workspace, cx) = overview(events, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.side.agents.as_mut().unwrap().summary = Some(summary());
        cx.notify();
    });
    cx.run_until_parked();
    let tool = cx.debug_bounds("agents-overview").expect("the agents scroll");
    let dock = cx.debug_bounds("agents-facts").expect("the facts dock");
    assert!(
        dock.top() >= tool.bottom(),
        "the dock {dock:?} sits under the scroll {tool:?}"
    );
    let pane = cx.update(|window, _| window.viewport_size());
    assert!(
        (dock.bottom() - pane.height).abs() < px(2.),
        "the dock {dock:?} ends at the pane's bottom {pane:?}"
    );
    for fact in ["Context", "Environment", "Session"] {
        let head = cx
            .debug_bounds(selector(format!("agent-fact-{fact}")))
            .unwrap_or_else(|| panic!("{fact} has a head"));
        assert_eq!(head.size.height, px(28.), "{fact}'s head is one 28 px row");
    }
}

#[gpui_kit::test]
fn the_open_context_splits_what_fills_it(cx: &mut TestAppContext) {
    let (workspace, cx) = overview(Vec::new(), cx);
    workspace.update(cx, |workspace, cx| {
        workspace.side.agents.as_mut().unwrap().summary = Some(summary());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("context-split").is_none(), "folded, the split hides");
    let head = cx.debug_bounds("agent-fact-Context").expect("the Context head");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
    let split = cx
        .debug_bounds("context-split")
        .expect("open, the bar splits the tokens used");
    assert_eq!(split.size.height, px(6.));
}

#[gpui_kit::test]
fn context_facts_show_the_reported_autocompact_limit(cx: &mut TestAppContext) {
    let events: Vec<WbEvent> = serde_json::from_value(json!([
        {"kind":"session", "nexusSessionId":null, "nativeId":null, "model":"claude-fable-5-2", "via":"subscription", "resumed":false},
        {"kind":"user", "text":"/autocompact 400k"},
        {"kind":"text", "id":"reply", "text":"Auto-compact window for Fable 5.2 set to 400k tokens", "parent":null},
        {"kind":"turnEnd", "turnId":"turn", "status":"completed", "costUsd":null, "durationMs":1, "error":null}
    ]))
    .unwrap();
    let (workspace, cx) = overview(events, cx);
    workspace.update(cx, |workspace, cx| {
        let state = workspace.side.agents.as_mut().unwrap();
        state.compaction.push(&state.events);
        state.autocompact = state
            .compaction
            .limit(SessionAgent::Claude, Some("anthropic/claude-fable-5.2"));
        assert_eq!(state.autocompact, Some(400_000));
        state.summary = Some(summary());
        cx.notify();
    });
    cx.run_until_parked();
    let head = cx.debug_bounds("agent-fact-Context").expect("the Context head");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("agents-autocompact-limit").is_some(),
        "the reported 400K limit appears beside model capacity"
    );
}

/// [`summary`] paid through Nexus Gateway, in dollars, not by the person's plan.
fn nexus_summary() -> ThreadSummary {
    ThreadSummary {
        via: nexus_workbench::event::Via::Nexus,
        ..summary()
    }
}

#[gpui_kit::test]
fn the_open_session_leads_with_its_cost_and_offers_the_connection(cx: &mut TestAppContext) {
    let (workspace, cx) = overview(Vec::new(), cx);
    workspace.update(cx, |workspace, cx| {
        workspace.side.agents.as_mut().unwrap().summary = Some(nexus_summary());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("crew-cost-bar").is_none(),
        "folded, the cost split hides with the rest"
    );
    let head = cx.debug_bounds("agent-fact-Session").expect("the Session head");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("crew-cost-bar").is_some(),
        "open, the lead's share shows"
    );
    let button = cx.debug_bounds("agents-connection").expect("Connection details");
    assert_eq!(button.size.height, px(28.), "a 28 px button, as the Connection pane's");
}

#[gpui_kit::test]
fn a_sub_agent_replaces_the_note(cx: &mut TestAppContext) {
    let (_, cx) = overview(vec![agent("child", "Inspect layout")], cx);
    assert!(cx.debug_bounds("agents-alone").is_none());
}

#[gpui_kit::test]
fn a_waiting_agent_gets_a_card_above_the_tree(cx: &mut TestAppContext) {
    let approval = WbEvent::Approval {
        request_id: "req".into(),
        tool_use_id: Some("use".into()),
        tool: "Bash".into(),
        input: json!({"command": "cargo test -p nexus-types"}),
        description: None,
        suggestions: vec![],
        parent: Some("child".into()),
    };
    let (_, cx) = overview(vec![agent("child", "Check the contract"), approval], cx);
    assert!(cx.debug_bounds("needs-you").is_some(), "a waiting agent has a card");
    assert!(
        cx.debug_bounds("agents-key-hints").is_none(),
        "the key hints wait for the list's focus"
    );
}

/// Opens the Commands section with a click on its head: commands that serve no port start folded.
fn open_commands(cx: &mut VisualTestContext) {
    assert!(
        cx.debug_bounds("background-commands").is_none(),
        "commands that serve no port start folded"
    );
    let head = cx.debug_bounds("section-commands").expect("the Commands head");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn sections_fold_on_a_click_on_their_head(cx: &mut TestAppContext) {
    let (_, cx) = overview(vec![agent("child", "Inspect layout")], cx);
    let head = cx.debug_bounds("section-agents").expect("the Agents head");
    assert_eq!(head.size.height, px(28.), "a 28 px head, as the dock's");
    assert!(cx.debug_bounds("crew-row-child").is_some(), "Agents starts open");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("crew-row-child").is_none(), "folded, the rows hide");
}

#[gpui_kit::test]
fn many_commands_fold_under_more_and_unfold_on_click(cx: &mut TestAppContext) {
    let count = model::COMMANDS_SHOWN + 3;
    let events = (0..count)
        .map(|ix| command(&format!("sh{ix}"), &format!("npm run watch:{ix}")))
        .collect();
    let (workspace, cx) = overview(events, cx);
    open_commands(cx);
    let ids = command_ids(&workspace, cx);
    assert_eq!(ids.len(), count, "every command is live");
    for (ix, id) in ids.iter().enumerate() {
        let shown = cx.debug_bounds(selector(format!("crew-command-{id}"))).is_some();
        assert_eq!(shown, ix < model::COMMANDS_SHOWN, "command {ix} shown: {shown}");
    }
    let more = cx
        .debug_bounds("all-background-commands")
        .expect("the rest fold under N more");
    cx.simulate_click(more.center(), Modifiers::none());
    cx.run_until_parked();
    let all = workspace.read_with(cx, |workspace, _| {
        workspace.side.agents.as_ref().unwrap().show_all_commands
    });
    let size = cx.update(|window, _| window.viewport_size());
    assert!(all, "the click on {more:?} in {size:?} shows every command");
    for id in &ids {
        assert!(
            cx.debug_bounds(selector(format!("crew-command-{id}"))).is_some(),
            "after the click every command shows"
        );
    }
}

#[gpui_kit::test]
fn the_keys_skip_folded_commands(cx: &mut TestAppContext) {
    let count = model::COMMANDS_SHOWN + 2;
    let events = (0..count)
        .map(|ix| command(&format!("sh{ix}"), &format!("serve {ix}")))
        .collect();
    let (workspace, cx) = overview(events, cx);
    workspace.update(cx, |workspace, cx| {
        for _ in 0..count + 4 {
            workspace.agent_key("down", cx);
        }
        let cursor = workspace.side.agents.as_ref().unwrap().cursor.clone();
        assert_eq!(cursor.as_deref(), Some("lead"), "a folded section's rows are skipped");
    });
    open_commands(cx);
    let ids = command_ids(&workspace, cx);
    let last_shown = ids[model::COMMANDS_SHOWN - 1].clone();
    workspace.update(cx, |workspace, cx| {
        for _ in 0..count + 4 {
            workspace.agent_key("down", cx);
        }
        let cursor = workspace.side.agents.as_ref().unwrap().cursor.clone();
        assert_eq!(
            cursor.as_deref(),
            Some(last_shown.as_str()),
            "Down stops at the last command on screen"
        );
    });
}

/// A session on the person's plan shows no dollars: the Session fact names the plan, and its fold has no cost split.
#[gpui_kit::test]
fn a_plan_session_shows_no_cost(cx: &mut TestAppContext) {
    let (workspace, cx) = overview(Vec::new(), cx);
    workspace.update(cx, |workspace, cx| {
        workspace.side.agents.as_mut().unwrap().summary = Some(summary());
        cx.notify();
    });
    cx.run_until_parked();
    let head = cx.debug_bounds("agent-fact-Session").expect("the Session head");
    cx.simulate_click(head.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("crew-cost-bar").is_none(),
        "no cost split on the person's plan"
    );
}
