//! Consent, upload and the move off sealed sync, then the phone's socket and list.

use serde_json::{Value, json};

use super::harness::{outcome, within};
use super::world::{World, last_seq};

/// The phone says yes first: nothing is stored before the desktop's yes, and `/live` connects on its own.
pub(super) async fn phone_enables(w: &World) {
    let asked = w.phone.op("consent", json!({})).await;
    w.found.check(
        asked["acceptedAt"].is_null() && asked["endToEnd"] == false,
        "consent: GET /v1/computers/consent before a yes",
        &asked,
    );
    let enabled = w.phone.op("enable", json!({"timeoutMs": 10_000})).await;
    w.found.check(
        enabled["live"] == true,
        "C3: /live connects on its own once Remote control is on",
        &enabled,
    );
    if enabled["live"] != true {
        // The case is recorded; a trip to the background and back opens it, so the rest can run.
        w.phone.op("foreground", json!({})).await;
        w.phone
            .op("waitState", json!({"kind": "live", "timeoutMs": 15_000}))
            .await;
    }
    let consented = w.phone.op("consent", json!({})).await;
    w.found.check(
        consented["acceptedAt"].is_i64(),
        "consent: the phone's yes is recorded (PUT)",
        &consented,
    );
    let stored = w.setup.probe(&w.schema, &w.tenant);
    w.found.check(
        stored.rows == 0,
        "consent: nothing is stored before the desktop's yes",
        format!("{stored:?}"),
    );
}

/// The desktop's yes is recorded, and the desktop serves its sessions. The sealed copy goes only once Gateway holds
/// every event of it. A new-session screen the phone opens at once, while the computer's presence still says off,
/// describes the computer once the presence turns on.
pub(super) async fn desktop_serves(w: &World) {
    w.desktop()
        .api
        .answer_remote_control(true, Some(crate::now_ms()))
        .await
        .expect("the desktop's yes");
    let (early, ()) = tokio::join!(early_screen(w), serves(w));
    let projects_ok = early["projects"]
        .as_array()
        .is_some_and(|projects| projects.iter().any(|row| row["id"] == w.project.as_str()));
    w.found.check(
        projects_ok,
        "presence: a new-session screen opened right after the desktop's yes describes the computer once it turns on",
        &early,
    );
}

/// The phone opens a new-session screen as soon as the session server carries the computer.
async fn early_screen(w: &World) -> Value {
    let carried = w
        .phone
        .op("carried", json!({"computerId": w.computer, "timeoutMs": 15_000}))
        .await;
    let described = w
        .phone
        .op(
            "describe",
            json!({"computerId": w.computer, "screen": "early", "timeoutMs": 45_000}),
        )
        .await;
    if carried["ok"] == true {
        described
    } else {
        json!({"carried": carried, "described": described})
    }
}

async fn serves(w: &World) {
    let recorded = within(15, || async {
        let record = w.as_desktop("consent").get("/v1/computers/consent").await.ok()?;
        record["acceptedAt"].as_i64()
    })
    .await;
    w.found.check(
        recorded.is_some(),
        "consent: the desktop's yes is recorded (PUT)",
        "no acceptedAt",
    );

    let sync_id = &w.hello_sync;
    let held = within(90, || async {
        let sessions = w.listed().await?;
        last_seq(&sessions, sync_id).filter(|held| *held >= w.sealed_last)
    })
    .await;
    w.found.check(
        held.is_some(),
        "serve: Gateway holds every event of a session sealed before",
        format!("not all of {} after 90 s", w.sealed_last),
    );
    // Sealed sync goes on beside the session server: phones that read only sealed copies still see every session.
    let mut sealed = (0, String::new());
    for _ in 0..10 {
        sealed = outcome(&w.direct.get(&format!("/v1/threads/{sync_id}")).await);
        if sealed.0 != 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    w.found.check(
        sealed.0 == 200,
        "migration: the sealed copy stays once served",
        format!("{sealed:?} within 10 s of Gateway holding it"),
    );
    let events = w.events(sync_id).await;
    w.found.check(
        events
            .as_ref()
            .is_ok_and(|page| page["events"].to_string().contains("Hello")),
        "serve: the session's events are on Gateway",
        format!("{events:?}"),
    );
}

/// A session whose sealed copy a desktop from before deleted seals again, whole, under a new id, while the session
/// server keeps it under its own id.
pub(super) async fn deleted_copy_seals_again(w: &World) {
    let old = w.desktop().sync_id(&w.hello).expect("synced");
    w.delete_sealed_copy(&old).await;
    // Sealed sync passes (as its loop does) until the session's sealed copy holds every event again.
    let sealed = w.desktop().sealed(&w.direct, &w.hello).await;
    let new = w.desktop().sync_id(&w.hello);
    w.found.check(
        sealed.is_some() && new.as_ref().is_some_and(|new| *new != old),
        "migration: a session whose sealed copy went seals again, whole, under a new id",
        format!("was {old}, now {new:?}, sealed to {sealed:?}"),
    );
    let still = w
        .phone
        .op("listed", json!({"sessionId": w.hello_sync, "timeoutMs": 10_000}))
        .await;
    w.found.check(
        still["ok"] == true,
        "migration: the phone still lists it under its session server id",
        &still,
    );
}

/// The phone lists the sessions Gateway already holds.
pub(super) async fn phone_lists(w: &World) {
    let shown = w
        .phone
        .op("listed", json!({"sessionId": w.hello_sync, "timeoutMs": 10_000}))
        .await;
    let fetched = w.phone.op("fetches", json!({})).await;
    let read_list = fetched
        .as_array()
        .expect("fetches")
        .iter()
        .any(|entry| entry["method"] == "GET" && entry["path"] == "/v1/computers/sessions");
    w.found.check(
        shown["ok"] == true && read_list,
        "C2: the phone lists existing sessions (GET /v1/computers/sessions)",
        format!("listed {}, read the list {read_list}", shown["ok"]),
    );
}
