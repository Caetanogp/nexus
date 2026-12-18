//! The organization's end-to-end switch across the two Gateway copies, and withdrawal.

use serde_json::json;

use super::super::{DeviceKey, register};
use super::harness::{outcome, signed, within};
use super::world::{World, last_seq};

/// The switch goes on, on copy B, while the computer's socket is on copy A; then off again within the key cache's
/// 300 s, and the app starts again and serves.
pub(super) async fn switch(w: &mut World) {
    let keys_before = w.setup.probe(&w.schema, &w.tenant).keys;
    let open_before = w.router.serving();
    let switched = std::time::Instant::now();
    w.direct
        .put("/v1/orgs/session-encryption", json!({"endToEnd": true}))
        .await
        .expect("end-to-end on");
    // Gateway's ping recheck runs every 20 s; the switch itself closes the socket well before that.
    let closed = within(3, || async { (w.router.serving() == 0).then(|| switched.elapsed()) }).await;
    w.found.check(
        open_before > 0 && closed.is_some(),
        "C4: the switch on copy B closes the socket on copy A",
        format!("{open_before} open before, closed after {closed:?}"),
    );
    let phone_end = w
        .phone
        .op(
            "waitState",
            // Past Gateway's 20 s ping recheck, so this case reads the close whenever it comes (C4 checks when).
            json!({"kind": "unavailable", "reason": "end_to_end_org", "timeoutMs": 30_000}),
        )
        .await;
    w.found.check(
        phone_end["ok"] == true,
        "H7: the phone reads the close as end_to_end_org",
        &phone_end,
    );
    let stored = w.setup.probe(&w.schema, &w.tenant);
    w.found.check(
        stored.rows == 0 && stored.keys.is_empty(),
        "C4: an end-to-end organization keeps no rows or keys",
        format!("{stored:?}"),
    );
    let laptop_key = DeviceKey::generate();
    let laptop = register(&w.direct, &laptop_key, "Laptop").await;
    let refused = outcome(
        &signed(&w.public, &w.api_key, "live", &laptop, &laptop_key)
            .get("/v1/computers/sessions")
            .await,
    );
    w.found.check(
        refused == (409, "end_to_end_org".into()),
        "H7: an end-to-end organization answers 409 before the consent check",
        format!("{refused:?}"),
    );
    let resealed = w.desktop().sealed(&w.direct, &w.hello).await;
    w.found.check(
        resealed.is_some(),
        "C4/H7: the desktop returns its sessions to sealed sync",
        w.desktop().serve_state(),
    );

    w.direct
        .put("/v1/orgs/session-encryption", json!({"endToEnd": false}))
        .await
        .expect("end-to-end off");
    w.restart_desktop().await;
    let w = &*w;
    let served = within(90, || async {
        let sessions = w.listed().await?;
        let hello = w.desktop().sync_id(&w.hello)?;
        last_seq(&sessions, &hello).filter(|last| *last >= 0).map(|_| sessions)
    })
    .await;
    let mut readable = served.is_some();
    for session in served.iter().flatten() {
        readable &= w
            .events(session["sessionId"].as_str().unwrap_or_default())
            .await
            .is_ok();
    }
    w.found.check(
        readable,
        "C4: after the switch goes off, sessions upload again and read on the other copy",
        format!(
            "{}; hello is {:?}; the list answers {:?}",
            w.desktop().serve_state(),
            w.desktop().sync_id(&w.hello),
            outcome(&w.as_desktop("live").get("/v1/computers/sessions").await)
        ),
    );
    let keys_after = w.setup.probe(&w.schema, &w.tenant).keys;
    w.found.check(
        keys_after.iter().max() > keys_before.iter().max(),
        "C4: a new data key version after the switch goes off",
        format!("before {keys_before:?}, after {keys_after:?}"),
    );
    w.phone.op("foreground", json!({})).await;
    let again = w
        .phone
        .op("waitState", json!({"kind": "live", "timeoutMs": 15_000}))
        .await;
    w.found.check(
        again["ok"] == true,
        "the phone serves again after the switch goes off",
        &again,
    );
}

/// The phone's Off, then the desktop's: the records go, and the sessions go back to sealed sync.
pub(super) async fn withdrawal(w: &World) {
    w.phone.op("withdraw", json!({})).await;
    let withdrawn = w.phone.op("consent", json!({})).await;
    w.found.check(
        withdrawn["acceptedAt"].is_null(),
        "withdrawal: the phone's record goes",
        &withdrawn,
    );
    let state = w.phone.op("state", json!({})).await;
    w.found.check(
        state["state"]["kind"] != "live",
        "withdrawal: the phone's socket closes",
        &state["state"],
    );
    w.desktop()
        .api
        .set_code_control(false)
        .await
        .expect("Remote control off");
    let emptied = within(20, || async {
        w.setup.probe(&w.schema, &w.tenant).sessions.is_empty().then_some(())
    })
    .await;
    w.found.check(
        emptied.is_some(),
        "withdrawal: the computer's sessions leave Gateway",
        "",
    );
    let back = w.desktop().sealed(&w.direct, &w.hello).await;
    w.found.check(
        back.is_some(),
        "withdrawal: the desktop's sessions go back to sealed sync",
        "",
    );
}
