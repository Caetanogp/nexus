//! A desktop from before the viewers contract: without `x-nexus-serve: viewers-v1`, Gateway answers it as an end-to-end
//! organization, so it stays on sealed sync.

use super::world::World;

/// Before any yes, the desktop's device asks as a legacy desktop: its record reads end-to-end, and its yes and its
/// `serve` socket get 409 `end_to_end_org`. The same device with the header reads the organization as it is.
pub(super) async fn desktop_refused(w: &World) {
    let legacy = w.as_desktop("consent").get("/v1/computers/consent").await;
    w.found.check(
        legacy.as_ref().is_ok_and(|record| record["endToEnd"] == true),
        "legacy: GET /v1/computers/consent without x-nexus-serve says endToEnd",
        format!("{legacy:?}"),
    );
    let current = w.desktop_record().await;
    w.found.check(
        current
            .as_ref()
            .is_some_and(|record| record["endToEnd"] == false && record["viewersReady"] == false),
        "legacy: with x-nexus-serve the same device reads endToEnd false, and viewers not ready",
        format!("{current:?}"),
    );
    let put = super::harness::outcome(
        &w.as_desktop("consent")
            .put("/v1/computers/consent", serde_json::json!({}))
            .await,
    );
    w.found.check(
        put == (409, "end_to_end_org".into()),
        "legacy: PUT /v1/computers/consent without x-nexus-serve answers 409 end_to_end_org",
        format!("{put:?}"),
    );
    let serve = w.legacy_serve().await;
    w.found.check(
        serve == (409, "end_to_end_org".into()),
        "legacy: the serve socket without x-nexus-serve answers 409 end_to_end_org",
        format!("{serve:?}"),
    );
    let stored = w.setup.probe(&w.schema, &w.tenant);
    w.found.check(
        stored.rows == 0 && stored.keys.is_empty(),
        "legacy: Gateway stores nothing for a legacy desktop",
        format!("{stored:?}"),
    );
}
