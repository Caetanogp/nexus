//! Many conversations in the Assistant, on the production Workspace with a fixture backend that answers the agent API
//! from the test: `+` and ⇧⌘J start one, the title opens the list, and a row opens an old one with its history. The
//! window draws after each answer, so a panic in a render fails the test.
use super::super::navigation::test_backend::BackendProbe;
use super::super::overlay::OverlaySlot as _;
use super::super::{Auth, NewConversation, View, Workspace, machine_source::MachineSource};
use super::ListState;
use crate::agent::{Call, Chunk, Entry};
use crate::gateway::{Account, Verb};
use crate::pages::PageId;
use crate::pages::agent::AgentPage;
use chrono::{Duration, Utc};
use gpui_kit::{Context, Entity, Task, TestAppContext, VisualTestContext, Window};
use nexus_desktop_core::agent_conversations::{ARCHIVE_FAILED, NEW_TITLE};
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

/// Answer the last call that `matches` with `body`, then let the window draw.
fn answer(backend: &BackendProbe, matches: impl Fn(&Call) -> bool, chunks: Vec<Chunk>, cx: &mut VisualTestContext) {
    let sender = {
        let calls = backend.agent_calls.lock().expect("agent calls");
        let (_, sender) = calls
            .iter()
            .rev()
            .find(|(call, _)| matches(call))
            .expect("the call was made");
        sender.clone()
    };
    for chunk in chunks {
        sender.unbounded_send(chunk).expect("the call reads its answer");
    }
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn json_reply(status: u16, body: Value) -> Vec<Chunk> {
    vec![
        head(status, "application/json"),
        Chunk::Data(body.to_string().into_bytes()),
        Chunk::End,
    ]
}

fn is_list(call: &Call) -> bool {
    matches!(call, Call::Conversations { .. })
}

fn list_calls(backend: &BackendProbe) -> usize {
    let calls = backend.agent_calls.lock().expect("agent calls");
    calls.iter().filter(|(call, _)| is_list(call)).count()
}

fn open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<AgentPage> {
    let page = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_agent(None, window, cx);
        workspace.assistant_kept_page().expect("kept")
    });
    cx.run_until_parked();
    page
}

/// Ask `text` in the thread and let the answer start in `conversation`; `done` ends it.
fn ask(
    workspace: &Entity<Workspace>,
    backend: &BackendProbe,
    text: &str,
    conversation: &str,
    done: bool,
    cx: &mut VisualTestContext,
) {
    workspace.update_in(cx, |workspace, window, cx| workspace.hand_off(text.into(), window, cx));
    cx.run_until_parked();
    let mut chunks = vec![
        head(200, "text/event-stream"),
        sse("started", &json!({ "conversation": conversation }).to_string()),
    ];
    if done {
        let reply =
            json!({ "status": 200, "conversation": conversation, "messages": [{ "kind": "answer", "text": "Done." }] });
        chunks.extend([sse("done", &reply.to_string()), Chunk::End]);
    }
    answer(backend, |call| matches!(call, Call::Ask { .. }), chunks, cx);
}

fn title(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| workspace.assistant_thread_title(cx))
}

fn row(id: &str, title: &str, updated: chrono::DateTime<Utc>) -> Value {
    json!({ "id": id, "title": title, "surface": "desktop", "updatedAt": updated.to_rfc3339(), "turns": 2, "preview": "" })
}

/// Done when: the person starts two conversations, opens the first again from the list, and sees its history. On the
/// way: `+` and ⇧⌘J open an empty thread with the composer focused, not while an answer streams; the title follows
/// the open conversation; the list is newest first, with "Inactive" at the bottom, a dot on a reply not seen, and a
/// search by title; and the next ⌘J opens the conversation used last.
#[gpui_kit::test]
fn two_conversations_and_the_first_opens_again_from_the_list(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    // The account is known: the list is read once, and it is empty.
    assert_eq!(list_calls(&backend), 1);
    answer(
        &backend,
        is_list,
        json_reply(200, json!({ "conversations": [], "next": null })),
        cx,
    );
    assert_eq!(title(&workspace, cx), NEW_TITLE);

    // The first conversation: its title is its first message until the list has one.
    ask(&workspace, &backend, "Plan my day\nwith the gym", "c1", true, cx);
    assert_eq!(title(&workspace, cx), "Plan my day");

    // ⇧⌘J over the thread: a new, empty conversation with the composer focused. The view stays the thread.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_new_conversation(&NewConversation, window, cx)
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(matches!(workspace.view, View::Page(PageId::Agent)))
    });
    page.read_with(cx, |page, _| {
        assert_eq!(page.conversation(), None);
        assert!(page.entries().is_empty());
    });
    assert!(cx.update(|window, cx| page.read(cx).composer_focused(window, cx)));
    assert_eq!(title(&workspace, cx), NEW_TITLE);

    // The second conversation. While its answer streams, `+` starts nothing.
    ask(&workspace, &backend, "Book the dentist", "c2", false, cx);
    let started = workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_assistant_conversation(window, cx)
    });
    assert!(!started, "not while the answer streams");
    let done = json!({ "status": 200, "conversation": "c2", "messages": [{ "kind": "answer", "text": "Booked." }] });
    answer(
        &backend,
        |call| matches!(call, Call::Ask { .. }),
        vec![sse("done", &done.to_string()), Chunk::End],
        cx,
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.conversation().map(String::from)),
        Some("c2".into())
    );

    // The title opens the list and reads it again. c1 has a reply since the person left it (from Slack).
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_conversation_list(window, cx)
    });
    workspace.read_with(cx, |workspace, _| assert!(workspace.overlay.conversation_list()));
    assert_eq!(list_calls(&backend), 2);
    let now = Utc::now();
    let rows = json!({ "conversations": [
        row("c0", "Trip to Lisbon", now - Duration::days(5)),
        row("c2", "Book the dentist", now - Duration::minutes(1)),
        row("c1", "Plan my day", now + Duration::minutes(1)),
    ], "next": null });
    answer(&backend, is_list, json_reply(200, rows), cx);
    workspace.read_with(cx, |workspace, _| {
        let list = &workspace.assistant.conversations;
        assert_eq!(list.state, ListState::Ready);
        let ids: Vec<_> = list.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2", "c0"], "newest first");
        let shown = nexus_desktop_core::agent_conversations::filter(&list.rows, "");
        let (recent, inactive) = nexus_desktop_core::agent_conversations::groups(&shown, Utc::now());
        assert_eq!(recent.len(), 2);
        assert_eq!(inactive.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["c0"]);
        let seen = &workspace.assistant.marks.seen;
        let unread = |id: &str| seen.unread(list.rows.iter().find(|row| row.id == id).expect("a row"), Some("c2"));
        assert!(unread("c1"), "a reply in c1 since the person left it");
        assert!(!unread("c2") && !unread("c0"));
    });
    assert_eq!(title(&workspace, cx), "Book the dentist");

    // The search box narrows the list by title; the list still draws.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.assistant.conversations.query = "PLAN".into();
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    workspace.read_with(cx, |workspace, _| {
        let list = &workspace.assistant.conversations;
        let shown = nexus_desktop_core::agent_conversations::filter(&list.rows, &list.query);
        assert_eq!(shown.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["c1"]);
    });

    // A row opens the first conversation again: the list closes, the thread reads it back and shows its history.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_listed_conversation("c1", window, cx)
    });
    workspace.read_with(cx, |workspace, _| assert!(!workspace.overlay.conversation_list()));
    let read = Call::Read {
        path: "/agent/conversations/c1".into(),
    };
    let turns = json!({ "turns": [
        { "role": "user", "text": "Plan my day\nwith the gym" },
        { "role": "assistant", "text": "Done." },
        { "role": "assistant", "text": "The gym moved to 7." },
    ]});
    answer(&backend, |call| *call == read, json_reply(200, turns), cx);
    page.read_with(cx, |page, _| {
        assert_eq!(page.conversation(), Some("c1"));
        assert_eq!(page.entries().len(), 3);
        assert_eq!(page.entries()[0], Entry::User("Plan my day\nwith the gym".into()));
    });
    assert!(cx.update(|window, cx| page.read(cx).composer_focused(window, cx)));
    assert_eq!(title(&workspace, cx), "Plan my day");
    workspace.read_with(cx, |workspace, _| {
        let list = &workspace.assistant.conversations;
        let c1 = list.rows.iter().find(|row| row.id == "c1").expect("c1");
        assert!(!workspace.assistant.marks.seen.unread(c1, None), "opened, so seen");
        // The next ⌘J, after a restart too, opens the conversation used last.
        assert_eq!(workspace.assistant.marks.conversation.as_deref(), Some("c1"));
    });
}

/// The agent API has the list off (404): the title is plain text and opens nothing, `+` still starts a conversation,
/// and the list is not read again. ⇧⌘J away from the thread opens it on a new conversation.
#[gpui_kit::test]
fn a_list_that_is_off_hides_the_list_and_keeps_new_conversation(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    answer(&backend, is_list, json_reply(404, json!({ "error": "not_found" })), cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.assistant.conversations.state, ListState::Hidden);
        assert!(!workspace.conversation_list_on());
    });
    workspace.update(cx, |workspace, cx| workspace.read_conversations(None, cx));
    assert_eq!(list_calls(&backend), 1, "not read again");

    ask(&workspace, &backend, "Plan my day", "c1", true, cx);
    assert_eq!(title(&workspace, cx), "Plan my day");
    let started = workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_assistant_conversation(window, cx)
    });
    assert!(started);
    page.read_with(cx, |page, _| assert_eq!(page.conversation(), None));
    assert_eq!(title(&workspace, cx), NEW_TITLE);

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_assistant(PageId::AgentMemory, window, cx);
        workspace.on_new_conversation(&NewConversation, window, cx);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(matches!(workspace.view, View::Page(PageId::Agent)))
    });
    page.read_with(cx, |page, _| assert_eq!(page.conversation(), None));
}

/// A list that cannot be read says so in one line, and the chat still works.
#[gpui_kit::test]
fn a_list_that_fails_says_so_and_opens(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    open(&workspace, cx);
    answer(
        &backend,
        is_list,
        json_reply(503, json!({ "error": "conversations_unavailable" })),
        cx,
    );
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_conversation_list(window, cx)
    });
    answer(
        &backend,
        is_list,
        json_reply(503, json!({ "error": "conversations_unavailable" })),
        cx,
    );
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.assistant.conversations.state, ListState::Unavailable);
        assert!(workspace.overlay.conversation_list());
        assert!(workspace.conversation_list_on());
    });
}

/// Done when: an answer that ends makes the page read the conversation's children from Gateway, the cards hold what
/// the shared fixture says, and Stop reaches that session's own route, once. A failed read keeps the cards. Leaving
/// the conversation drops them.
#[gpui_kit::test]
fn an_answer_that_ends_reads_the_children_and_stop_reaches_the_session(cx: &mut TestAppContext) {
    use nexus_client::agent_routes;
    use nexus_desktop_core::agent_children::Lifecycle;
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let fixture_body: Value = serde_json::from_str(include_str!(
        "../../../../crates/nexus-desktop-core/tests/fixtures/assistant_children.json"
    ))
    .expect("the shared fixture is JSON");
    backend.answers.lock().expect("answers").push((
        Verb::Get,
        agent_routes::conversation_children("c_1"),
        fixture_body,
    ));
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    answer(
        &backend,
        is_list,
        json_reply(200, json!({ "conversations": [], "next": null })),
        cx,
    );
    assert!(
        page.read_with(cx, |page, _| page.child_list().is_empty()),
        "no conversation, no children"
    );

    ask(&workspace, &backend, "Fix the decoder tests", "c_1", true, cx);
    cx.run_until_parked();
    let reads = backend.reads.lock().expect("reads").clone();
    assert!(
        reads
            .iter()
            .any(|path| *path == agent_routes::conversation_children("c_1")),
        "{reads:?}"
    );
    let states: Vec<_> = page.read_with(cx, |page, _| {
        page.child_list().iter().map(|child| child.lifecycle).collect()
    });
    assert_eq!(
        states,
        [
            Some(Lifecycle::NeedsYou),
            Some(Lifecycle::Failed),
            None,
            Some(Lifecycle::NeedsYou)
        ]
    );

    let id = "cs_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    // Only what Stop sends: the shell may have written before (presence).
    let from = backend.sent.lock().expect("sent").len();
    page.update(cx, |page, cx| page.stop_child(id, cx));
    cx.run_until_parked();
    // Gateway still lists it as needing the person: the card says "Stopping…", and a second press sends nothing.
    assert_eq!(
        page.read_with(cx, |page, _| page.child_state_line(id)).as_deref(),
        Some("Stopping…")
    );
    page.update(cx, |page, cx| page.stop_child(id, cx));
    cx.run_until_parked();
    let writes: Vec<_> = backend.sent.lock().expect("sent")[from..]
        .iter()
        .filter(|(verb, _, _)| *verb != Verb::Get)
        .map(|(_, path, body)| (path.clone(), body.clone()))
        .collect();
    assert_eq!(writes, [(agent_routes::session_stop(id), None)]);

    // Steering: the relayed prompt's answers, Take over and Hand back each reach the session's own route, once. A
    // child with no prompt takes no answer.
    let taken = "cs_dddddddddddddddddddddddddddddddddddddddd";
    let from = backend.sent.lock().expect("sent").len();
    page.update(cx, |page, cx| {
        assert!(page.answer_child(id, "r2", true, "", cx));
        assert!(page.answer_child(id, "r2", false, "Not on main.", cx));
        assert!(
            !page.answer_child(id, "r1", true, "", cx),
            "a click answers only the prompt it was drawn for, not one a poll put in its place"
        );
        assert!(
            !page.answer_child(taken, "r2", true, "", cx),
            "a taken-over child relays no prompt"
        );
        page.relay_child(id, false, cx);
        page.relay_child(taken, true, cx);
    });
    cx.run_until_parked();
    let writes: Vec<_> = backend.sent.lock().expect("sent")[from..]
        .iter()
        .filter(|(verb, _, _)| *verb != Verb::Get)
        .map(|(_, path, body)| (path.clone(), body.clone()))
        .collect();
    assert_eq!(
        writes,
        [
            (
                agent_routes::session_approvals(id),
                Some(json!({ "requestId": "r2", "decision": "allow" }))
            ),
            (
                agent_routes::session_approvals(id),
                Some(json!({ "requestId": "r2", "decision": "deny", "message": "Not on main." }))
            ),
            (agent_routes::session_take_over(id), None),
            (agent_routes::session_hand_back(taken), None),
        ]
    );

    // A body that is not a list keeps the cards as they were.
    *backend.answers.lock().expect("answers") = vec![(
        Verb::Get,
        agent_routes::conversation_children("c_1"),
        json!({ "error": "down" }),
    )];
    page.update(cx, |page, cx| page.read_children(cx));
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |page, _| page.child_list().len()), 4);

    // A new conversation drops the cards of the one left, so Stop and Tell it… cannot reach its sessions.
    page.update_in(cx, |page, window, cx| page.start_over(window, cx));
    assert!(page.read_with(cx, |page, _| page.child_list().is_empty()));

    // Opening another conversation reads its own children at once, beside its read-back.
    backend.reads.lock().expect("reads").clear();
    let opened = page.update_in(cx, |page, window, cx| page.open_conversation("c_2", window, cx));
    assert!(opened);
    assert!(page.read_with(cx, |page, _| page.child_list().is_empty()));
    let reads = backend.reads.lock().expect("reads").clone();
    assert!(
        reads
            .iter()
            .any(|path| *path == agent_routes::conversation_children("c_2")),
        "{reads:?}"
    );
}

fn row_ids(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, _| {
        let rows = &workspace.assistant.conversations.rows;
        rows.iter().map(|row| row.id.clone()).collect()
    })
}

fn archive(workspace: &Entity<Workspace>, backend: &BackendProbe, id: &str, status: u16, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.archive_listed_conversation(id, window, cx)
    });
    let call = Call::archive(id).expect("an id");
    answer(backend, |sent| *sent == call, json_reply(status, json!({})), cx);
}

fn reads(backend: &BackendProbe) -> Vec<Call> {
    let calls = backend.agent_calls.lock().expect("agent calls");
    calls
        .iter()
        .filter(|(call, _)| matches!(call, Call::MarkRead { .. }))
        .map(|(call, _)| call.clone())
        .collect()
}

/// The dot is the agent API's `unread`, or a reply not seen here. Opening a conversation reads it up to the row shown,
/// and an answer that ends in the open one reads it up to now.
#[gpui_kit::test]
fn opening_a_conversation_or_an_answer_ending_in_it_reads_it_at_the_agent_api(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let updated = Utc::now() - Duration::minutes(5);
    let mut unread = row("c1", "Plan my day", updated);
    unread["unread"] = json!(true);
    let rows = json!({ "conversations": [unread, row("c2", "Book the dentist", updated)], "next": null });
    answer(&backend, is_list, json_reply(200, rows), cx);
    let dots = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let open = workspace.assistant_conversation(cx);
            let list = &workspace.assistant.conversations;
            let seen = &workspace.assistant.marks.seen;
            list.rows
                .iter()
                .filter(|row| seen.dot(row, open.as_deref()))
                .map(|row| row.id.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(dots(&workspace, cx), ["c1"], "the agent API's mark on a first list");

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_listed_conversation("c1", window, cx)
    });
    assert_eq!(reads(&backend), [Call::mark_read("c1", Some(updated)).expect("an id")]);
    let read = Call::Read {
        path: "/agent/conversations/c1".into(),
    };
    answer(
        &backend,
        |call| *call == read,
        json_reply(200, json!({ "turns": [] })),
        cx,
    );
    answer(
        &backend,
        |call| matches!(call, Call::MarkRead { .. }),
        json_reply(200, json!({})),
        cx,
    );
    // The dot went at once, and stays gone when the person leaves c1.
    page.update_in(cx, |page, window, cx| page.start_over(window, cx));
    assert_eq!(
        page.read_with(cx, |page, _| page.conversation().map(String::from)),
        None
    );
    assert!(dots(&workspace, cx).is_empty());

    ask(&workspace, &backend, "And the gym?", "c3", true, cx);
    assert_eq!(
        reads(&backend).last(),
        Call::mark_read("c3", None).as_ref(),
        "up to now"
    );
}

/// Archive: done or gone (404) drops the row, and an open thread on it moves to a new conversation. A failure keeps
/// the row and shows the list's failure line.
#[gpui_kit::test]
fn an_archived_conversation_leaves_the_list_and_the_thread_moves_off_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let backend = BackendProbe::new();
    let (workspace, cx) = fixture(cx, &backend);
    let page = open(&workspace, cx);
    let now = Utc::now();
    let rows = json!({ "conversations": [
        row("c1", "Plan my day", now),
        row("c2", "Book the dentist", now - Duration::minutes(1)),
        row("c3", "Trip to Lisbon", now - Duration::days(5)),
    ], "next": null });
    answer(&backend, is_list, json_reply(200, rows.clone()), cx);
    ask(&workspace, &backend, "Plan my day", "c1", true, cx);
    // The list is open, so each row draws with its archive button.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_conversation_list(window, cx)
    });
    answer(&backend, is_list, json_reply(200, rows), cx);

    archive(&workspace, &backend, "c2", 200, cx);
    assert_eq!(row_ids(&workspace, cx), ["c1", "c3"], "done");
    archive(&workspace, &backend, "c3", 404, cx);
    assert_eq!(row_ids(&workspace, cx), ["c1"], "gone already");

    archive(&workspace, &backend, "c1", 503, cx);
    assert_eq!(row_ids(&workspace, cx), ["c1"], "a failure keeps the row");
    workspace.read_with(cx, |workspace, _| {
        let list = &workspace.assistant.conversations;
        assert!(list.archive_failed, "its own line");
        assert_eq!(list.state, ListState::Ready, "the list still reads");
    });
    assert!(
        cx.debug_bounds("assistant-archive-failed").is_some(),
        "the line draws: {ARCHIVE_FAILED}"
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.conversation().map(String::from)),
        Some("c1".into())
    );

    archive(&workspace, &backend, "c1", 200, cx);
    assert!(row_ids(&workspace, cx).is_empty());
    workspace.read_with(cx, |workspace, _| {
        assert!(
            !workspace.assistant.conversations.archive_failed,
            "the next archive clears the line"
        )
    });
    page.read_with(cx, |page, _| {
        assert_eq!(page.conversation(), None, "the open one moved to a new conversation");
        assert!(page.entries().is_empty());
    });
    assert_eq!(title(&workspace, cx), NEW_TITLE);
}
