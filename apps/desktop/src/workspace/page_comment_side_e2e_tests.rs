//! Headless, end to end: a comment thread talks to Nexus in a side chat of the page's session on this computer. The
//! first comment sent to Nexus opens the thread's side chat; a reply goes to the same one; each answer shows in the
//! thread; a change the side chat says the comment asks for is queued in the session; no chat opens.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::Workspace;
use super::super::page_comments::LocalAgent;
use super::super::runs::{Runs, Source};
use super::CardOn;
use super::card_e2e_tests::{answer, card, click, page_says, pin, pinned_thread};
use super::comments_e2e_tests::comments_path;
use super::retry_tests::{FRESH, draw, open, workspace};
use crate::gateway::Verb;
use crate::paths::IsolatedAppSettings;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_workbench::event::{StoredEvent, TurnStatus, WbEvent};
use serde_json::{Value, json};

/// The page's session and the workbench commands it got.
#[derive(Default)]
struct Store {
    calls: Vec<(&'static str, Value)>,
    events: Vec<StoredEvent>,
}

impl Store {
    fn log(&mut self, event: WbEvent) {
        let seq = self.events.len() as i64 + 1;
        self.events.push(StoredEvent {
            thread_id: "t_side".into(),
            seq,
            at: 1_000 + seq,
            event,
        });
    }

    /// The side chat answers a message at once: a change for "too tall", small talk otherwise.
    fn answer(&mut self, text: &str) {
        let said = if text.ends_with("The header is too tall.") {
            format!(
                "I'll make the header shorter.\n{}",
                super::super::page_comment_answers::CHANGE_LINE
            )
        } else {
            "Doing well. Anything else to change?".to_string()
        };
        self.log(WbEvent::User {
            text: text.into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        });
        self.log(WbEvent::Text {
            id: format!("m{}", self.events.len()),
            text: said,
            parent: None,
        });
        self.log(WbEvent::TurnEnd {
            turn_id: format!("turn{}", self.events.len()),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        });
    }
}

fn side_summary() -> Value {
    json!({"id":"t_side","projectId":"p","title":"Side chat","agent":"claude","model":null,
        "permissionMode":"plan","via":"nexus","status":"idle","costUsd":0.,"nexusSessions":[],
        "createdAt":1000,"updatedAt":1000,"archived":false,"sideChat":true,"sourceThreadId":"t_parent"})
}

fn runs(store: &Arc<Mutex<Store>>) -> Runs {
    let store = store.clone();
    let source = Source::Local {
        data: "fixture-store".into(),
        scope: "fixture-org".into(),
    };
    Runs::deferred_source(
        source,
        Arc::new(move |name, args| {
            let (send, receive) = futures::channel::oneshot::channel();
            let mut store = store.lock().unwrap();
            store.calls.push((name, args.clone()));
            let answer = match name {
                "wb_side_chat" => Ok(side_summary()),
                "wb_send_files" if args["threadId"] == "t_side" => {
                    store.answer(args["text"].as_str().unwrap_or_default());
                    Ok(Value::Null)
                }
                "wb_send_files" => Ok(Value::Null),
                "wb_thread_events" => Ok(serde_json::to_value(&store.events).unwrap()),
                _ => Err(format!("{name} is not in this fixture")),
            };
            drop(send.send(answer));
            receive
        }),
    )
}

/// The thread's replies, as (who, what).
fn replies(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    workspace.read_with(cx, |workspace, cx| {
        let (rail, _) = workspace.page.as_ref().unwrap().comments.as_ref().unwrap();
        let thread = rail.read(cx).thread("pcm_1").cloned().unwrap();
        thread
            .replies
            .iter()
            .map(|reply| (super::super::page_comment_rules::byline(reply), reply.body.clone()))
            .collect()
    })
}

/// Let the side chat's paced read run.
fn read_side(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(3));
    draw(cx);
}

#[gpui_kit::test]
fn a_thread_talks_to_nexus_in_a_side_chat_of_the_page_session(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let backend = super::comments_e2e_tests::gateway(json!([]));
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": [], "owner": true }),
    );
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    let store = Arc::new(Mutex::new(Store::default()));
    let agent = LocalAgent {
        title: "Launch plan".into(),
        origin: Some(("t_parent".into(), runs(&store))),
        here: None,
        start: None,
    };
    workspace.update(cx, |workspace, cx| {
        let (rail, _) = workspace.page.as_ref().unwrap().comments.as_ref().unwrap();
        rail.clone().update(cx, |rail, cx| rail.set_agent(Some(agent), cx));
    });
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": pin(), "name": "Home", "point": [220, 160] }),
        cx,
    );
    answer(&backend, Verb::Post, comments_path(), pinned_thread());
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": [pinned_thread()], "owner": true }),
    );
    let places = workspace.read_with(cx, |workspace, _| workspace.journal.places.len());
    cx.simulate_input("The header is too tall.");
    draw(cx);
    click("page-comment-card-send", cx);
    // The fixture's side chat answers at once; its read comes on the next poll.
    read_side(cx);

    let answer_with_change = format!(
        "I'll make the header shorter.\n\n{}",
        super::super::page_comment_answers::CHANGE_SENT
    );
    assert_eq!(
        replies(&workspace, cx),
        vec![("Nexus".to_string(), answer_with_change.clone())],
        "the side chat's answer shows in the thread"
    );
    let calls = store.lock().unwrap().calls.clone();
    let opened: Vec<&Value> = calls
        .iter()
        .filter(|(n, _)| *n == "wb_side_chat")
        .map(|(_, a)| a)
        .collect();
    assert_eq!(
        opened,
        vec![&json!({ "threadId": "t_parent" })],
        "a side chat of the page's session"
    );
    let to_session: Vec<&Value> = calls
        .iter()
        .filter(|(n, a)| *n == "wb_send_files" && a["threadId"] == "t_parent")
        .map(|(_, a)| a)
        .collect();
    assert_eq!(to_session.len(), 1, "the change is queued in the session once");
    assert_eq!(to_session[0]["queued"], true);
    assert!(
        to_session[0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("> The header is too tall.") && text.contains("writePageVersion"))
    );

    // A reply goes to the same side chat.
    let reply = json!({
        "id": "pcm_3", "threadId": "pcm_1", "author": "Ana Ruiz", "mine": true, "body": "Hey, how are you?",
        "createdAt": "2026-12-03T10:01:00Z"
    });
    answer(&backend, Verb::Post, comments_path(), reply.clone());
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": [pinned_thread(), reply], "owner": true }),
    );
    assert_eq!(
        card(&workspace, cx).map(|(on, _)| on),
        Some(CardOn::Thread("pcm_1".into())),
        "the card stays on the thread while Nexus answers"
    );
    click("page-comment-card-field", cx);
    cx.simulate_input("Hey, how are you?");
    draw(cx);
    click("page-comment-card-send", cx);
    draw(cx);
    read_side(cx);
    let calls = store.lock().unwrap().calls.clone();
    assert_eq!(
        calls.iter().filter(|(n, _)| *n == "wb_side_chat").count(),
        1,
        "the thread's side chat opened once"
    );
    assert_eq!(
        replies(&workspace, cx),
        vec![
            ("Nexus".to_string(), answer_with_change),
            ("Ana Ruiz".to_string(), "Hey, how are you?".to_string()),
            ("Nexus".to_string(), "Doing well. Anything else to change?".to_string()),
        ],
        "the conversation reads in order"
    );
    let changes = calls
        .iter()
        .filter(|(n, a)| *n == "wb_send_files" && a["threadId"] == "t_parent")
        .count();
    assert_eq!(
        changes, 1,
        "small talk changes nothing, and the first change is not sent again"
    );
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.journal.places.len()),
        places,
        "no chat or session opened"
    );
    assert_eq!(
        card(&workspace, cx).map(|(on, _)| on),
        Some(CardOn::Thread("pcm_1".into())),
        "the thread stays open in its card"
    );
    // The thread keeps its side chat for the next run.
    let kept = crate::paths::page_comment_sides("pag_1").expect("kept");
    assert_eq!(kept["threads"]["pcm_1"]["side"], "t_side");
    assert_eq!(kept["changed"], json!(["pcm_1"]));
}
