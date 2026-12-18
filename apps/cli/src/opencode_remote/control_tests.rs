use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::*;
use crate::opencode_remote::fake::Fake;

const SESSION: &str = "ses_test";

async fn control() -> (Fake, Arc<Control>, mpsc::UnboundedReceiver<WbEvent>) {
    let fake = Fake::start().await;
    let (events, seen) = mpsc::unbounded_channel();
    let control = Control::new(fake.api.clone(), events);
    control.lock().session = Some(SESSION.into());
    (fake, control, seen)
}

fn drain(seen: &mut mpsc::UnboundedReceiver<WbEvent>) -> Vec<WbEvent> {
    std::iter::from_fn(|| seen.try_recv().ok()).collect()
}

fn asked(id: &str, save: &[&str]) -> Value {
    json!({"type": "permission.asked", "data": {"id": id, "sessionID": SESSION, "action": "shell",
        "resources": ["npm test"], "save": save, "source": {"type": "tool", "messageID": "msg_1", "id": "call_1"}}})
}

fn approve(request_id: &str, decision: Decision, answers: Option<Value>) -> Action {
    Action::Approve {
        request_id: request_id.into(),
        decision,
        message: None,
        answers: answers.and_then(|answers| answers.as_object().cloned()),
    }
}

#[tokio::test]
async fn a_permission_is_the_phone_s_approval_and_the_tui_s_answer_resolves_it() {
    let (_fake, control, mut seen) = control().await;
    control.event(&asked("per_1", &["npm test *"]));
    control.event(&asked("per_1", &["npm test *"]));
    let mut other = asked("per_2", &[]);
    other["data"]["sessionID"] = json!("ses_other");
    control.event(&other);
    let events = drain(&mut seen);
    assert_eq!(events.len(), 1, "once, and only this session's: {events:?}");
    let WbEvent::Approval {
        tool,
        input,
        tool_use_id,
        suggestions,
        ..
    } = &events[0]
    else {
        panic!("an approval: {events:?}");
    };
    assert_eq!((tool.as_str(), &input["command"]), ("Bash", &json!("npm test")));
    assert_eq!((tool_use_id.as_deref(), suggestions.len()), (Some("call_1"), 1));

    control.event(&json!({"type": "permission.replied",
        "data": {"sessionID": SESSION, "requestID": "per_1", "reply": "always"}}));
    assert!(matches!(&drain(&mut seen)[..],
        [WbEvent::ApprovalResolved { request_id, decision: Decision::AllowSession, .. }] if request_id == "per_1"));
    let late = control.perform_action(approve("per_1", Decision::Allow, None)).await;
    assert!(late.is_err(), "an answered request takes no second answer");
}

#[tokio::test]
async fn the_phone_allows_once_when_opencode_offers_no_rule_to_keep() {
    let (fake, control, mut seen) = control().await;
    control.event(&asked("per_1", &[]));
    drain(&mut seen);
    control
        .perform_action(approve("per_1", Decision::AllowSession, None))
        .await
        .expect("answered");
    assert_eq!(
        fake.requests(),
        [(
            "POST".to_string(),
            format!("/api/session/{SESSION}/permission/per_1/reply"),
            json!({"decision": "once", "message": null})
        )]
    );
    control.event(&json!({"type": "permission.replied",
        "data": {"sessionID": SESSION, "requestID": "per_1", "reply": "once"}}));
    let events = drain(&mut seen);
    assert!(
        matches!(
            &events[..],
            [
                WbEvent::Notice { .. },
                WbEvent::ApprovalResolved {
                    decision: Decision::Allow,
                    ..
                }
            ]
        ),
        "{events:?}"
    );
}

#[tokio::test]
async fn the_phone_answers_a_form_by_question_and_opencode_gets_its_values() {
    let (fake, control, mut seen) = control().await;
    control.event(
        &json!({"type": "form.created", "data": {"form": {"id": "frm_1", "sessionID": SESSION,
        "title": "Setup", "fields": [
            {"key": "fw", "type": "string", "title": "Which framework?",
             "options": [{"value": "react", "label": "React"}, {"value": "vue", "label": "Vue"}]},
            {"key": "ok", "type": "boolean", "title": "Proceed?", "required": true},
            {"key": "extras", "type": "multiselect", "title": "Extras?",
             "options": [{"value": "lint", "label": "Lint"}, {"value": "test", "label": "Test"}]},
            {"key": "token", "type": "string", "hidden": true}
        ]}}}),
    );
    let events = drain(&mut seen);
    let [WbEvent::Approval { tool, input, .. }] = &events[..] else {
        panic!("a question: {events:?}");
    };
    assert_eq!(tool, QUESTION_TOOL);
    let questions = input["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 3, "a hidden field is not asked");
    assert_eq!(questions[2]["multiSelect"], json!(true));

    let missing = control
        .perform_action(approve(
            "frm_1",
            Decision::Allow,
            Some(json!({"Which framework?": "React"})),
        ))
        .await;
    assert!(missing.is_err_and(|why| why.contains("Proceed?")));
    let answers = json!({"Which framework?": "Vue", "Proceed?": "Yes", "Extras?": "Lint, Test"});
    control
        .perform_action(approve("frm_1", Decision::Allow, Some(answers)))
        .await
        .expect("answered");
    assert_eq!(
        fake.requests().last().cloned(),
        Some((
            "POST".to_string(),
            format!("/api/session/{SESSION}/form/frm_1/reply"),
            json!({"answer": {"fw": "vue", "ok": true, "extras": ["lint", "test"]}})
        ))
    );
}

#[tokio::test]
async fn a_declined_form_is_cancelled_and_a_message_is_a_prompt() {
    let (fake, control, _seen) = control().await;
    control.event(
        &json!({"type": "form.created", "data": {"form": {"id": "frm_1", "sessionID": SESSION,
        "title": "Setup", "fields": [{"key": "fw", "type": "string", "title": "Which?"}]}}}),
    );
    control
        .perform_action(approve("frm_1", Decision::Deny, None))
        .await
        .expect("declined");
    control
        .perform_action(Action::Send { text: "Use Vue".into() })
        .await
        .expect("sent");
    control.perform_action(Action::Stop).await.expect("stopped");
    let requests: Vec<(String, String)> = fake.requests().into_iter().map(|(m, p, _)| (m, p)).collect();
    assert_eq!(
        requests,
        [
            ("DELETE".to_string(), format!("/api/session/{SESSION}/form/frm_1")),
            ("POST".to_string(), format!("/api/session/{SESSION}/prompt")),
            ("POST".to_string(), format!("/api/session/{SESSION}/interrupt")),
        ]
    );
}

#[tokio::test]
async fn a_model_change_switches_the_session_model_by_provider() {
    let (fake, control, _seen) = control().await;
    let refused = control.perform_action(Action::Model { model: "sol".into() }).await;
    assert!(refused.is_err());
    control
        .perform_action(Action::Model {
            model: "openrouter/anthropic/sonnet".into(),
        })
        .await
        .expect("switched");
    assert_eq!(
        fake.requests(),
        [(
            "POST".to_string(),
            format!("/api/session/{SESSION}/model"),
            json!({"model": {"providerID": "openrouter", "id": "anthropic/sonnet"}})
        )]
    );
}

#[test]
fn an_event_frame_is_its_data_and_a_heartbeat_is_nothing() {
    assert_eq!(frame_event(b": heartbeat\n\n"), None);
    assert_eq!(
        frame_event(b"event: message\ndata: {\"type\":\"form.replied\"}\n\n"),
        Some(json!({"type": "form.replied"}))
    );
}
