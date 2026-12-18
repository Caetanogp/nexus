//! Requests and commands from the phone, answered and run by the desktop.

use serde_json::{Value, json};

use super::super::WbEvent;
use super::super::control::control_wait;
use super::harness::within;
use super::world::{World, prompts, turns};
use crate::event::TurnStatus;

/// describeProjects, then startSession, from the phone's new-session screen.
pub(super) async fn new_session(w: &World) {
    // The desktop's yes turns its presence on at its next beat. The screen reads the presence once, so it opens after that.
    let on = within(30, || async {
        let listed = w.direct.get("/v1/computers").await.ok()?;
        let computers = listed["computers"].as_array()?.clone();
        computers
            .iter()
            .any(|each| each["computerId"] == w.computer.as_str() && each["enabled"] == true)
            .then_some(())
    })
    .await;
    w.found.check(
        on.is_some(),
        "presence: the desktop's yes turns its presence on",
        "Gateway still lists it off after 30 s",
    );
    let described = w
        .phone
        .op("describe", json!({"computerId": w.computer, "timeoutMs": 15_000}))
        .await;
    let projects_ok = described["projects"]
        .as_array()
        .is_some_and(|projects| projects.iter().any(|row| row["id"] == w.project.as_str()));
    let (answer, listed) = if projects_ok {
        (Value::Null, String::new())
    } else {
        // What the desktop answers the phone's own request, and the presence Gateway lists, for the record.
        let answer = w
            .phone
            .op(
                "request",
                json!({"computerId": w.computer, "request": {"kind": "describeProjects"}, "timeoutMs": 15_000}),
            )
            .await;
        (answer, format!("{:?}", w.direct.get("/v1/computers").await))
    };
    w.found.check(
        projects_ok,
        "C1: describeProjects from the phone",
        format!("{described}; the desktop answered {answer}; Gateway lists {listed}"),
    );

    let started = w
        .phone
        .op(
            "start",
            json!({"computerId": w.computer, "projectId": w.project, "text": "Phone-created first prompt", "timeoutMs": 20_000}),
        )
        .await;
    let created = started["created"].is_object();
    w.found.check(created, "C1: startSession from the phone", &started);
    w.found.check(
        created && started["sealedReads"].as_array().is_some_and(|reads| reads.is_empty()),
        "H1: a served start reads no sealed thread",
        format!(
            "created {}, sealed reads {}",
            started["created"], started["sealedReads"]
        ),
    );
    w.found.check(
        started["created"]["ready"] == true,
        "H1: a served start opens its session",
        &started,
    );
    // The driver watched the new id as soon as the computer answered, before its first upload.
    let opened = match started["created"]["threadId"].as_str() {
        Some(id) => {
            w.phone
                .op(
                    "events",
                    json!({"sessionId": id, "as": "created", "field": "text", "value": "Phone-created first prompt", "timeoutMs": 20_000}),
                )
                .await
        }
        None => Value::Null,
    };
    w.found.check(
        opened["events"].to_string().contains("Phone-created first prompt"),
        "startSession: the new session's screen, watched before its first upload, gets its events",
        &opened,
    );
    let wb = &w.desktop().wb;
    let ran = within(30, || async {
        wb.threads().ok()?.iter().find_map(|thread| {
            let events = wb.events(&thread.id, 0).ok()?;
            (prompts(&events) == ["Phone-created first prompt"]).then_some(())
        })
    })
    .await;
    w.found
        .check(ran.is_some(), "C1: the desktop ran the phone's startSession once", "");
}

/// The phone's command on the hello session: `action`, waiting up to `timeout` ms for its end.
pub(super) async fn command(w: &World, action: Value, timeout: u64) -> Value {
    w.phone
        .op(
            "command",
            json!({"computerId": w.computer, "sessionId": w.hello_sync, "action": action, "timeoutMs": timeout}),
        )
        .await
}

/// Send, approve and stop on the served session, watched live from the phone.
pub(super) async fn commands(w: &World) {
    let wb = &w.desktop().wb;
    w.phone
        .op("watch", json!({"computerId": w.computer, "sessionId": w.hello_sync}))
        .await;
    let sent = command(w, json!({"kind": "send", "text": "tool"}), 30_000).await;
    w.found
        .check(sent["done"]["state"] == "completed", "send: completed", &sent);
    let approval = within(30, || async {
        wb.events(&w.hello, 0)
            .ok()?
            .into_iter()
            .find_map(|event| match event.event {
                WbEvent::Approval { request_id, .. } => Some(request_id),
                _ => None,
            })
    })
    .await;
    if let Some(request) = approval {
        let seen = w
            .phone
            .op(
                "events",
                json!({"sessionId": w.hello_sync, "field": "requestId", "value": request, "timeoutMs": 15_000}),
            )
            .await;
        w.found.check(
            seen["events"].to_string().contains(&request),
            "watch: the phone sees the approval request live",
            "",
        );
        let approved = command(
            w,
            json!({"kind": "approve", "requestId": request, "decision": "allow", "message": null, "answers": null}),
            30_000,
        )
        .await;
        w.found.check(
            approved["done"]["state"] == "completed",
            "approve: completed",
            &approved,
        );
        control_wait(wb, &w.hello, |events| turns(events) == 2).await;
    } else {
        w.found
            .check(false, "send: the agent asked for an approval", "none came");
    }
    let slow = command(w, json!({"kind": "send", "text": "slow"}), 30_000).await;
    w.found
        .check(slow["done"]["state"] == "completed", "send: a long turn starts", &slow);
    let stopped = command(w, json!({"kind": "stop"}), 30_000).await;
    w.found
        .check(stopped["done"]["state"] == "completed", "stop: completed", &stopped);
    let ended = within(30, || async {
        let events = wb.events(&w.hello, 0).ok()?;
        (turns(&events) == 3).then_some(events)
    })
    .await;
    w.found.check(
        ended.as_ref().is_some_and(|events| {
            matches!(
                events.last().map(|event| &event.event),
                Some(WbEvent::TurnEnd {
                    status: TurnStatus::Interrupted,
                    ..
                })
            ) && prompts(events) == ["Hello", "tool", "slow"]
        }),
        "stop: the turn ends interrupted, and each prompt ran once",
        format!("{:?}", ended.map(|events| prompts(&events))),
    );
}
