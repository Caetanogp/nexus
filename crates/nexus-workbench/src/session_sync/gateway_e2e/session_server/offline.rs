//! The computer away, and a session it deletes.

use std::time::Duration;

use serde_json::json;

use super::harness::within;
use super::requests::command;
use super::world::{World, last_seq, prompts, turns};

/// A command waits in Gateway's queue while the computer is offline and runs once when it is back; a request ends
/// when it expires in the queue.
pub(super) async fn computer_away(w: &World) {
    w.router.set_serve_down(true);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (waiting, request) = tokio::join!(
        command(w, json!({"kind": "send", "text": "while away"}), 3_000),
        w.phone.op(
            "request",
            json!({"computerId": w.computer, "request": {"kind": "describeProjects"}, "timeoutMs": 150_000}),
        ),
    );
    w.found.check(
        waiting["timeout"] == true,
        "offline: a command to an offline computer waits",
        &waiting,
    );
    w.found.check(
        request["error"].is_string() && request["ms"].as_i64().is_some_and(|ms| ms < 140_000),
        "H8: a request that expires in Gateway's queue ends then, not at the phone's own timeout",
        &request,
    );
    w.router.set_serve_down(false);
    let wb = &w.desktop().wb;
    let ran = |wb: &crate::Workbench| {
        prompts(&wb.events(&w.hello, 0).unwrap_or_default())
            .iter()
            .filter(|text| *text == "while away")
            .count()
    };
    let delivered = within(90, || async { (ran(wb) > 0).then_some(()) }).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let count = ran(wb);
    w.found.check(
        delivered.is_some() && count == 1,
        "offline: the queued command runs once when the computer is back",
        format!("ran {count} times"),
    );
}

/// A session the desktop starts reaches the phone while its first turn runs: the phone watches it at once, so its
/// events may come before its row. Then the desktop deletes it, and it leaves Gateway's list, the phone's list and
/// Gateway's store.
pub(super) async fn new_then_deleted_session(w: &World) {
    let desktop = w.desktop();
    // `slow`: the stand-in agent works for 30 s, so the phone watches while the events come.
    let doomed = desktop.start("Doomed slow", &w.project).await;
    let doomed_id = within(15, || async { desktop.sync_id(&doomed) })
        .await
        .expect("a sync id");
    // A screen opened on the new id before the computer's first upload: Gateway does not hold the session yet.
    w.phone
        .op(
            "watch",
            json!({"computerId": w.computer, "sessionId": doomed_id, "as": "early"}),
        )
        .await;
    let shown = w
        .phone
        .op("listed", json!({"sessionId": doomed_id, "timeoutMs": 15_000}))
        .await;
    w.found.check(
        shown["ok"] == true,
        "new session: its row reaches the phone's list while its first turn runs",
        "",
    );
    // The person opens it from the list, as the app does; the turn's events and its row's changes keep coming.
    w.phone
        .op("watch", json!({"computerId": w.computer, "sessionId": doomed_id}))
        .await;
    let seen = w
        .phone
        .op(
            "events",
            json!({"sessionId": doomed_id, "field": "text", "value": "Doomed slow", "timeoutMs": 15_000}),
        )
        .await;
    w.found.check(
        seen["events"].to_string().contains("Doomed slow"),
        "new session: the phone watching it mid-turn gets its events",
        &seen,
    );
    let early = w
        .phone
        .op(
            "events",
            json!({"sessionId": doomed_id, "as": "early", "field": "text", "value": "Doomed slow", "timeoutMs": 15_000}),
        )
        .await;
    w.found.check(
        early["events"].to_string().contains("Doomed slow"),
        "new session: a watch opened before its first upload gets its events once it uploads",
        &early,
    );
    let ended = within(45, || async {
        let events = desktop.wb.events(&doomed, 0).ok()?;
        (turns(&events) == 1).then_some(())
    })
    .await;
    assert!(ended.is_some(), "the slow turn ended");
    let uploaded = within(30, || async {
        last_seq(&w.listed().await?, &doomed_id).filter(|last| *last >= 0)
    })
    .await;
    w.found.check(uploaded.is_some(), "serve: a new session uploads", "");
    desktop.wb.delete_thread(&doomed).await.expect("delete");
    let gone = within(20, || async {
        last_seq(&w.listed().await?, &doomed_id).is_none().then_some(())
    })
    .await;
    w.found
        .check(gone.is_some(), "H2: a deleted session leaves the list", "");
    let off_list = w
        .phone
        .op(
            "listed",
            json!({"sessionId": doomed_id, "gone": true, "timeoutMs": 10_000}),
        )
        .await;
    w.found.check(
        off_list["ok"] == true,
        "H2: a deleted session leaves the phone's list",
        "",
    );
    let stored = w.setup.probe(&w.schema, &w.tenant);
    w.found.check(
        !stored.sessions.contains(&doomed_id),
        "H2: a deleted session leaves no row",
        format!("{stored:?}"),
    );
}
