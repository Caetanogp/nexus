//! Gateway as it ships for now: every organization reads as end-to-end, so the desktop keeps its sessions on sealed sync.

use serde_json::json;

use super::super::{DeviceKey, register};
use super::harness::{copy, free_port, outcome, signed, within};
use super::world::World;

/// Before any yes, everything goes to a copy of the shipped build. It refuses the session server, stores nothing, and
/// the desktop seals a new session as before. Then the run goes back to the open copies, with Remote control off on
/// the desktop, so the next scenarios start from no answer.
pub(super) async fn shipped_gateway_refuses(w: &mut World) {
    let Some(bin) = w.setup.refusing.clone() else {
        w.found.check(
            false,
            "refusal: the shipped Gateway refuses every organization",
            "not run: set NEXUS_SESSION_SERVER_E2E_REFUSING_GATEWAY to Gateway built without session-server-open",
        );
        return;
    };
    let port = free_port().await;
    let mut refusing = copy(&bin, &w.setup, &w.schema, &w.public, port);
    refusing.start().await;
    w.router.send_everything_to(Some(port));
    checks(w).await;
    w.router.send_everything_to(None);
    refusing.stop().await;

    w.desktop()
        .api
        .set_code_control(false)
        .await
        .expect("Remote control off");
    w.restart_desktop().await;
}

async fn checks(w: &World) {
    let consent = w.phone.op("consent", json!({})).await;
    w.found.check(
        consent["endToEnd"] == true,
        "refusal: GET /v1/computers/consent says endToEnd",
        &consent,
    );
    let laptop_key = DeviceKey::generate();
    let laptop = register(&w.direct, &laptop_key, "Refused laptop").await;
    let listed = outcome(
        &signed(&w.public, &w.api_key, "live", &laptop, &laptop_key)
            .get("/v1/computers/sessions")
            .await,
    );
    w.found.check(
        listed == (409, "end_to_end_org".into()),
        "refusal: GET /v1/computers/sessions answers 409 end_to_end_org",
        format!("{listed:?}"),
    );

    w.desktop()
        .api
        .answer_remote_control(true, Some(crate::now_ms()))
        .await
        .expect("the desktop's yes");
    let refused = within(30, || async {
        w.desktop().serve_state().contains("end_to_end_org").then_some(())
    })
    .await;
    w.found.check(
        refused.is_some(),
        "refusal: the desktop's serve socket is refused with 409 end_to_end_org",
        w.desktop().serve_state(),
    );

    let project = w.project.clone();
    let local = w.desktop().session("Sealed while refused", &project).await;
    let sealed = w.desktop().sealed(&w.direct, &local).await;
    w.found.check(
        sealed.is_some(),
        "refusal: the desktop seals a new session as before",
        w.desktop().serve_state(),
    );
    let stored = w.setup.probe(&w.schema, &w.tenant);
    w.found.check(
        stored.rows == 0 && stored.keys.is_empty(),
        "refusal: Gateway stores nothing on the session server",
        format!("{stored:?}"),
    );
}
