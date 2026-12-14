//! The thread's live step line, quick replies and link cards (brand v5 A1), on the production Workspace
//! with a fixture backend that answers the agent API from the test. The window draws after each answer, so a panic in
//! a render fails the test.
use super::super::navigation::test_backend::BackendProbe;
use super::super::{Auth, View, Workspace, machine_source::MachineSource};
use crate::agent::{Call, Chunk};
use crate::gateway::Account;
use crate::pages::agent::AgentPage;
use gpui_kit::{Context, Entity, Task, TestAppContext, VisualTestContext, Window};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc, sync::Arc};

fn make(window: &mut Window, cx: &mut Context<Workspace>, backend: &BackendProbe) -> Workspace {
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let mut workspace = Workspace::with_machine_source(
        Arc::new(backend.clone()),
        events,
        arrivals,
        false,
        MachineSource::isolated(),
        window,
        cx,
    );
    workspace._code_poll = Task::ready(());
    workspace.auth = Auth::SignedIn;
    workspace.code_scope = Some(format!("{}|org-a", backend.url));
    workspace.side.open = false;
    workspace.journal.place_sink = Some(Rc::new(RefCell::new(vec![])));
    let account = Account::from_json(&json!({"tenant":{"id":"org-a","slug":"org-a","name":"Acme","kind":"company"},"user":{"id":"person-a","personId":"person-a","name":"A","email":"a@example.test"},"role":"member","permissions":[]})).expect("account wire fixture");
    workspace.accept_navigation_identity(&account, cx);
    workspace.org_scope.put_account(Some(account), cx);
    workspace.agent = true;
    workspace
}

fn fixture<'a>(cx: &'a mut TestAppContext, backend: &BackendProbe) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    cx.add_window_view(|window, cx| make(window, cx, backend))
}

fn sse(event: &str, data: &str) -> Chunk {
    Chunk::Data(format!("event: {event}\ndata: {data}\n\n").into_bytes())
}

fn head(status: u16, content_type: &str) -> Chunk {
    Chunk::Head {
        status,
        content_type: content_type.into(),
    }
}

/// The sender of the last call that `matches`.
fn sender(backend: &BackendProbe, matches: impl Fn(&Call) -> bool) -> futures::channel::mpsc::UnboundedSender<Chunk> {
    let calls = backend.agent_calls.lock().expect("agent calls");
    let (_, sender) = calls
        .iter()
        .rev()
        .find(|(call, _)| matches(call))
        .expect("the call was made");
    sender.clone()
}

fn send(sender: &futures::channel::mpsc::UnboundedSender<Chunk>, chunks: Vec<Chunk>, cx: &mut VisualTestContext) {
    for chunk in chunks {
        sender.unbounded_send(chunk).expect("the page reads its answer");
    }
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn is_ask(call: &Call) -> bool {
    matches!(call, Call::Ask { .. })
}

fn last_ask(backend: &BackendProbe) -> String {
    let calls = backend.agent_calls.lock().expect("agent calls");
    calls
        .iter()
        .rev()
        .find_map(|(call, _)| match call {
            Call::Ask { body } => Some(plain_ask(body.clone())),
            _ => None,
        })
        .expect("an ask")
}

/// The ask's body without the fields the Mac's thread adds to its asks for its text cards (`pages/agent/text_card.rs`).
/// They are never there off the Mac.
fn plain_ask(body: String) -> String {
    const MAC: &str = r#","surface":"desktop","texts":true"#;
    assert!(
        !body.contains(MAC) || nexus_desktop_core::agent_texts::TEXTS,
        "text cards on the Mac only: {body}"
    );
    body.replace(MAC, "")
}

fn open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<AgentPage> {
    let page = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_agent(None, window, cx);
        workspace.assistant_kept_page().expect("kept")
    });
    cx.run_until_parked();
    page
}

/// A1·C b and A1·D: while Nexus thinks the thread shows "Thinking", then each step line as the stream sends it. The
/// answer that asks has its quick replies under it, and a tap sends one as the person's next message; the replies
/// go while it is answered.
#[gpui_kit::test]
fn the_step_line_follows_the_stream_and_a_quick_reply_sends(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.hand_off("plan my day".into(), window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        page.read_with(cx, |page, cx| page.step_line(cx)).as_deref(),
        Some("Thinking")
    );

    let ask = sender(&backend, is_ask);
    send(
        &ask,
        vec![
            head(200, "text/event-stream"),
            sse("started", r#"{"conversation":"c1"}"#),
            sse("model", r#"{"model":"nexus/auto"}"#),
            sse("step", r#"{"line":"Reading your calendar"}"#),
        ],
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, cx| page.step_line(cx)).as_deref(),
        Some("Reading your calendar")
    );
    // A line that is not one plain line is read as nothing: the last good line stays.
    send(&ask, vec![sse("step", r#"{"line":"two\nlines"}"#)], cx);
    send(&ask, vec![sse("step", r#"{"line":"Searching Linear"}"#)], cx);
    assert_eq!(
        page.read_with(cx, |page, cx| page.step_line(cx)).as_deref(),
        Some("Searching Linear")
    );
    // Under Reduce motion the line still draws, still.
    cx.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.draw(cx).clear(cx);
        cx.set_reduce_motion(false);
    });

    send(
        &ask,
        vec![
            sse("text", r#"{"delta":"Two meetings. Tell Ana you are late?"}"#),
            sse(
                "done",
                r#"{"status":200,"conversation":"c1","messages":[{"kind":"answer","text":"Two meetings. Tell Ana you are late?","suggestions":["Tell them","Not now","tell them","Ask me later\nplease"]}]}"#,
            ),
            Chunk::End,
        ],
        cx,
    );
    assert_eq!(page.read_with(cx, |page, cx| page.step_line(cx)), None, "answered");
    assert_eq!(
        page.read_with(cx, |page, _| page.quick_replies()),
        vec!["Tell them".to_string(), "Not now".to_string()]
    );

    // A tap sends the reply's words, and the replies go while it is answered.
    page.update_in(cx, |page, window, cx| page.start_with("Tell them", window, cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(
        last_ask(&backend),
        r#"{"message":"Tell them","stream":true,"conversation":"c1"}"#
    );
    assert!(page.read_with(cx, |page, _| page.quick_replies()).is_empty());
}

/// A1·5: a session card draws under its answer with its state, a running one turns, and a desktop one opens a New
/// session draft from its `nexus://new?` link. An older "I opened an errand" notice draws as a plain notice, no card.
#[gpui_kit::test]
fn the_session_cards_show_their_state_and_open(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.hand_off("book the dentist and fix the decoder".into(), window, cx)
    });
    cx.run_until_parked();
    let older = json!({ "id": "i7", "goal": "Book the dentist", "status": "running", "at": "2026-11-18T09:00:00Z" });
    let notice = json!({ "kind": "notice", "topic": "errands", "state": "opened", "text": "I opened an errand.", "errand": older });
    let answer = json!({ "kind": "answer", "text": "It's a bigger job, so I set up a session.", "sessions": [
        { "where": "desktop", "state": "ready", "title": "Fix the decoder", "url": "nexus://new?prompt=fix%20the%20decoder", "repo": "acme/sim", "branch": "decoder-gru" },
        { "where": "synced", "state": "running", "title": "Codex session", "url": "https://nexus.test/app/org-a/sessions/t1" },
        { "where": "synced", "state": "done", "title": "Unsafe", "url": "javascript:alert(1)" }
    ]});
    let done = json!({ "status": 200, "conversation": "c1", "messages": [notice, answer] }).to_string();
    send(
        &sender(&backend, is_ask),
        vec![head(200, "text/event-stream"), sse("done", &done), Chunk::End],
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.link_cards()),
        vec![
            "session Fix the decoder · Ready to open · on decoder-gru".to_string(),
            "session Codex session · Running".to_string(),
        ]
    );
    assert_eq!(page.read_with(cx, |page, _| page.turning()), 1, "the running session");

    // The desktop session card fills a New session draft; nothing is sent.
    let asks = backend.agent_calls.lock().expect("agent calls").len();
    page.update_in(cx, |page, window, cx| {
        page.open_draft("nexus://new?prompt=fix%20the%20decoder", window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(workspace.read_with(cx, |workspace, _| matches!(workspace.view, View::NewCode)));
    assert_eq!(backend.agent_calls.lock().expect("agent calls").len(), asks);
}

/// A1 and A24·c: the composer's Auto chip shows the saved model and saves a pick, `@` lists the person's context and a
/// pick becomes a chip the ask carries, `/` picks a skill, and Enter without a menu still sends.
#[gpui_kit::test]
fn the_composer_has_the_chip_the_at_menu_and_the_skills(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let model = json!({ "model": "auto", "models": [{ "id": "anthropic/claude-haiku-4-5", "name": "Haiku 4.5", "maker": "anthropic" }] });
    let answer = |call: fn(&Call) -> bool, status: u16, body: Value, cx: &mut VisualTestContext| {
        let chunks = vec![
            head(status, "application/json"),
            Chunk::Data(body.to_string().into_bytes()),
            Chunk::End,
        ];
        send(&sender(&backend, call), chunks, cx);
    };
    answer(|call| matches!(call, Call::Model), 200, model, cx);
    assert_eq!(page.read_with(cx, |page, _| page.chip_label()).as_deref(), Some("Auto"));

    // A pick is saved and shown.
    page.update_in(cx, |page, window, cx| page.pick_model("fast", window, cx));
    cx.run_until_parked();
    answer(
        |call| matches!(call, Call::SaveModel { body } if body == r#"{"model":"fast"}"#),
        200,
        json!({ "model": "fast", "models": [], "saved": true }),
        cx,
    );
    assert_eq!(page.read_with(cx, |page, _| page.chip_label()).as_deref(), Some("Fast"));

    // `@` reads what it may pick, filters as the person types, and Enter makes a chip.
    page.update_in(cx, |page, window, cx| page.type_text("plan @", window, cx));
    cx.run_until_parked();
    answer(
        |call| matches!(call, Call::Context),
        200,
        json!({ "items": [
            { "kind": "connector", "id": "gmail", "label": "Gmail" },
            { "kind": "connector", "id": "linear", "label": "Linear" },
            { "kind": "note", "id": "n7", "label": "Book the dentist" }
        ] }),
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.menu_labels()),
        vec!["Gmail", "Linear", "Book the dentist"]
    );
    assert!(page.update_in(cx, |page, window, cx| page.press("down", window, cx)));
    assert!(page.update_in(cx, |page, window, cx| page.press("enter", window, cx)));
    assert_eq!(page.read_with(cx, |page, _| page.chips()), vec!["@Linear"]);
    assert_eq!(page.read_with(cx, |page, cx| page.typed(cx)), "plan ");

    // Esc closes a menu; with none open, the keys are the text field's.
    page.update_in(cx, |page, window, cx| page.type_text("plan @bo", window, cx));
    cx.run_until_parked();
    assert_eq!(
        page.read_with(cx, |page, _| page.menu_labels()),
        vec!["Book the dentist"]
    );
    assert!(page.update_in(cx, |page, window, cx| page.press("escape", window, cx)));
    assert!(page.read_with(cx, |page, _| page.menu_labels()).is_empty());
    assert!(!page.update_in(cx, |page, window, cx| page.press("enter", window, cx)));

    // Enter sends the words with the pick as context.
    page.update_in(cx, |page, window, cx| {
        page.type_text("plan dinner", window, cx);
        page.submit(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        last_ask(&backend),
        r#"{"message":"plan dinner","stream":true,"context":[{"kind":"connector","id":"linear"}]}"#
    );
    assert!(
        page.read_with(cx, |page, _| page.chips()).is_empty(),
        "the chips go with the words"
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// When the policy allows no model, the model menu says so and a pick saves nothing. A list that failed to load is not
/// a policy: the picker keeps working.
#[gpui_kit::test]
fn the_model_menu_says_so_when_the_policy_allows_no_model(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let model = json!({ "model": "auto", "models": [] });
    let chunks = vec![
        head(200, "application/json"),
        Chunk::Data(model.to_string().into_bytes()),
        Chunk::End,
    ];
    send(&sender(&backend, |call| matches!(call, Call::Model)), chunks, cx);
    assert_eq!(page.read_with(cx, |page, _| page.chip_label()).as_deref(), Some("Auto"));
    assert_eq!(
        page.read_with(cx, |page, _| page.model_note()).as_deref(),
        Some("No model Nexus may use in Acme")
    );

    // Nothing can be picked: no save is sent, and the chip keeps its word.
    page.update_in(cx, |page, window, cx| page.pick_model("fast", window, cx));
    cx.run_until_parked();
    let saved = backend
        .agent_calls
        .lock()
        .expect("agent calls")
        .iter()
        .any(|(call, _)| matches!(call, Call::SaveModel { .. }));
    assert!(!saved, "no model is allowed, so nothing is saved");
    assert_eq!(page.read_with(cx, |page, _| page.chip_label()).as_deref(), Some("Auto"));
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn an_unread_model_list_is_not_a_policy(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let model = json!({ "model": "auto", "models": [], "modelsError": "The models list is down." });
    let chunks = vec![
        head(200, "application/json"),
        Chunk::Data(model.to_string().into_bytes()),
        Chunk::End,
    ];
    send(&sender(&backend, |call| matches!(call, Call::Model)), chunks, cx);
    assert_eq!(page.read_with(cx, |page, _| page.model_note()), None);
    page.update_in(cx, |page, window, cx| page.pick_model("fast", window, cx));
    cx.run_until_parked();
    let saved = backend
        .agent_calls
        .lock()
        .expect("agent calls")
        .iter()
        .any(|(call, _)| matches!(call, Call::SaveModel { .. }));
    assert!(saved, "the picker still saves while the list is unknown");
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Where it runs: no chip until read, the place in force once read, a ruled-out place saves nothing, a pick is saved and
/// shown, and a refusal or a failure keeps the chip and says why in the open picker.
#[gpui_kit::test]
fn the_runs_on_chip_shows_and_saves_where_the_assistant_runs(cx: &mut TestAppContext) {
    use nexus_desktop_core::agent_runs_on::Place;
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let answer = |call: fn(&Call) -> bool, status: u16, body: Value, cx: &mut VisualTestContext| {
        let chunks = vec![
            head(status, "application/json"),
            Chunk::Data(body.to_string().into_bytes()),
            Chunk::End,
        ];
        send(&sender(&backend, call), chunks, cx);
    };
    let saves = || {
        backend
            .agent_calls
            .lock()
            .expect("agent calls")
            .iter()
            .filter(|(call, _)| matches!(call, Call::SaveRunsOn { .. }))
            .count()
    };
    assert_eq!(
        page.read_with(cx, |page, _| page.runs_on_label()),
        None,
        "unread: no chip"
    );
    answer(
        |call| matches!(call, Call::RunsOn),
        200,
        json!({ "runsOn": "cloud", "allowed": ["cloud", "this-computer"] }),
        cx,
    );
    assert_eq!(page.read_with(cx, |page, _| page.runs_on_label()), Some("Nexus Cloud"));

    // The limit rules out your own machine: nothing is sent.
    page.update_in(cx, |page, window, cx| page.pick_place(Place::OwnMachine, window, cx));
    cx.run_until_parked();
    assert_eq!(saves(), 0);

    // A pick is saved and shown.
    page.update_in(cx, |page, window, cx| page.pick_place(Place::ThisComputer, window, cx));
    cx.run_until_parked();
    answer(
        |call| matches!(call, Call::SaveRunsOn { body } if body == r#"{"runsOn":"this-computer"}"#),
        200,
        json!({ "runsOn": "this-computer", "allowed": ["cloud", "this-computer"], "saved": true }),
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.runs_on_label()),
        Some("This computer")
    );

    // Refused (the limit changed since the read), then failed: the chip keeps its place and the picker says why.
    for (status, line) in [
        (422, "Your organization does not allow that place."),
        (502, "Nexus could not save where it runs. Try again."),
    ] {
        page.update_in(cx, |page, window, cx| page.pick_place(Place::Cloud, window, cx));
        cx.run_until_parked();
        answer(
            |call| matches!(call, Call::SaveRunsOn { .. }),
            status,
            json!({ "error": "runs_on_not_allowed" }),
            cx,
        );
        assert_eq!(
            page.read_with(cx, |page, _| page.runs_on_label()),
            Some("This computer")
        );
        assert_eq!(page.read_with(cx, |page, _| page.runs_on_failure()), Some(line));
    }
    // Esc closes the picker and its line.
    assert!(page.update_in(cx, |page, window, cx| page.press("escape", window, cx)));
    assert_eq!(page.read_with(cx, |page, _| page.runs_on_failure()), None);
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// An older Gateway or agent API has no route (404): no chip, and the composer is as it was.
#[gpui_kit::test]
fn with_no_runs_on_route_there_is_no_chip(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let chunks = vec![
        head(404, "application/json"),
        Chunk::Data(br#"{"error":"not_found"}"#.to_vec()),
        Chunk::End,
    ];
    send(&sender(&backend, |call| matches!(call, Call::RunsOn)), chunks, cx);
    assert_eq!(page.read_with(cx, |page, _| page.runs_on_label()), None);
    assert!(!page.update_in(cx, |page, window, cx| page.press("escape", window, cx)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// A24·c: `/` opens only at the start, a skill is a chip, and a skill that needs words does not send without them.
#[gpui_kit::test]
fn a_skill_is_a_chip_and_needs_its_words(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    page.update_in(cx, |page, window, cx| page.type_text("see /br", window, cx));
    assert!(page.read_with(cx, |page, _| page.menu_labels()).is_empty());
    page.update_in(cx, |page, window, cx| page.type_text("/we", window, cx));
    assert_eq!(page.read_with(cx, |page, _| page.menu_labels()), vec!["/web"]);
    assert!(page.update_in(cx, |page, window, cx| page.press("tab", window, cx)));
    assert_eq!(page.read_with(cx, |page, _| page.chips()), vec!["/web"]);
    // No words: nothing is sent.
    let before = backend.agent_calls.lock().expect("agent calls").len();
    page.update_in(cx, |page, window, cx| page.submit(window, cx));
    cx.run_until_parked();
    assert_eq!(backend.agent_calls.lock().expect("agent calls").len(), before);
    page.update_in(cx, |page, window, cx| {
        page.type_text("cheap flights", window, cx);
        page.submit(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        last_ask(&backend),
        r#"{"message":"cheap flights","stream":true,"skill":"web"}"#
    );
}

/// Remembered with Undo: an answer's remembered notes are quiet rows with Undo, and a "Remembered" notice with its note
/// is only its row. Undo forgets the note: any success says "Forgotten.", and a failure offers Try again.
#[gpui_kit::test]
fn a_remembered_note_shows_a_row_and_undo_forgets_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.hand_off("remember that Ana is my sister".into(), window, cx)
    });
    cx.run_until_parked();
    let notice = json!({ "kind": "notice", "topic": "memory", "state": "remembered",
        "text": "Remembered. Ana is my sister\nI use it only when it helps.",
        "note": { "id": "n1", "text": "Ana is my sister" } });
    let answer = json!({ "kind": "answer", "text": "Noted.", "remembered": [
        { "id": "n2", "text": "You fly from Lisbon" },
        { "id": "../x", "text": "Bad id" }
    ]});
    let done = json!({ "status": 200, "conversation": "c1", "messages": [notice, answer] }).to_string();
    send(
        &sender(&backend, is_ask),
        vec![head(200, "text/event-stream"), sse("done", &done), Chunk::End],
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.remembered_lines()),
        vec![
            "Remembered: Ana is my sister · Undo".to_string(),
            "Remembered: You fly from Lisbon · Undo".to_string(),
        ]
    );

    let forget = |id: &'static str| move |call: &Call| matches!(call, Call::Delete { path } if path.ends_with(id));
    let answer = |status: u16, body: Value, call: &dyn Fn(&Call) -> bool, cx: &mut VisualTestContext| {
        let chunks = vec![
            head(status, "application/json"),
            Chunk::Data(body.to_string().into_bytes()),
            Chunk::End,
        ];
        send(&sender(&backend, call), chunks, cx);
    };

    // Undo: the row has no action while it forgets, then says "Forgotten.", even when the count is 0.
    page.update_in(cx, |page, window, cx| page.undo_remembered("n1", window, cx));
    cx.run_until_parked();
    assert_eq!(
        page.read_with(cx, |page, _| page.remembered_lines())[0],
        "Remembered: Ana is my sister"
    );
    answer(200, json!({ "forgotten": 0 }), &forget("/n1"), cx);
    assert_eq!(page.read_with(cx, |page, _| page.remembered_lines())[0], "Forgotten.");

    // A failed Undo says so and offers Try again; Try again forgets it.
    page.update_in(cx, |page, window, cx| page.undo_remembered("n2", window, cx));
    cx.run_until_parked();
    answer(500, json!({ "error": "internal" }), &forget("/n2"), cx);
    assert_eq!(
        page.read_with(cx, |page, _| page.remembered_lines())[1],
        "Remembered: You fly from Lisbon. Undo did not go through. · Try again"
    );
    page.update_in(cx, |page, window, cx| page.undo_remembered("n2", window, cx));
    cx.run_until_parked();
    answer(200, json!({ "forgotten": 1 }), &forget("/n2"), cx);
    assert_eq!(page.read_with(cx, |page, _| page.remembered_lines())[1], "Forgotten.");
}
