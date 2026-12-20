//! Project memory's "Bots with access" on the General tab, drawn: an admin sees each bot's row, its access menu,
//! Remove and Add bot; a member sees no list, and the grants are never read for them.

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::*;

fn memory_state(admin: bool) -> nexus_client::Result<Value> {
    Ok(
        json!({ "projectId": "web", "enabled": true, "memberWrite": false, "version": 3,
               "access": { "read": true, "write": admin, "admin": admin } }),
    )
}

/// The General tab of `web`, listed with `list`, with the Project memory section on.
fn general_with_memory(
    workspace: &Entity<Workspace>,
    backend: &BackendFixture,
    list: Value,
    cx: &mut VisualTestContext,
) -> Entity<ProjectPage> {
    gateway_with(workspace, backend, "acme", list, cx);
    let page = open(workspace, "gw:web", Tab::General, cx);
    page.update(cx, |page, cx| {
        page.memory_on = true;
        page.open_tab(Tab::General, cx);
    });
    cx.run_until_parked();
    names(backend, cx);
    page
}

#[gpui_kit::test]
fn an_admin_sees_the_bots_with_access_and_their_controls(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    general_with_memory(&workspace, &backend, seeded(), cx);
    let memory = nexus_client::project_memory::memory("web");
    let grants = nexus_client::project_memory::grants("web");
    assert!(!waits(&backend, &grants), "nothing before Memory answers");
    answer(&backend, &memory, memory_state(true), cx);
    assert!(drawn(cx, "project-memory-grants-loading"));
    answer(
        &backend,
        &grants,
        Ok(json!({ "grants": [
            { "botId": "bot_a", "projectId": "web", "read": true, "write": false, "grantedBy": "bob",
              "updatedAt": "2026-12-01T00:00:00Z" },
            { "botId": "bot_gone", "projectId": "web", "read": false, "write": false }
        ]})),
        cx,
    );
    answer(
        &backend,
        nexus_client::bots::BOTS,
        Ok(json!({ "bots": [{ "id": "bot_a", "name": "Shepherd" }, { "id": "bot_b", "name": "Scribe" }] })),
        cx,
    );
    assert!(drawn(cx, "project-memory-grants"));
    assert!(drawn(cx, "project-memory-grant-0"));
    // A bot missing from the organization's list still shows, and stays removable.
    assert!(drawn(cx, "project-memory-grant-1"));
    assert!(drawn(cx, "project-memory-grant-access-0"));
    assert!(drawn(cx, "project-memory-grant-remove-1"));
    assert!(drawn(cx, "project-memory-grants-add"));
}

#[gpui_kit::test]
fn a_failed_refresh_shows_why_and_retry_beside_the_rows(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let page = general_with_memory(&workspace, &backend, seeded(), cx);
    let grants = nexus_client::project_memory::grants("web");
    let one = json!({ "grants": [{ "botId": "bot_a", "projectId": "web", "read": true, "write": false }] });
    answer(
        &backend,
        &nexus_client::project_memory::memory("web"),
        memory_state(true),
        cx,
    );
    // The bots come first: Add bot draws, but stays shut until the grants are read.
    answer(&backend, nexus_client::bots::BOTS, Ok(json!({ "bots": [] })), cx);
    let shut = |page: &Entity<ProjectPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, cx| !page.mode.read(cx).page("web").unwrap().grants.can_add())
    };
    assert!(shut(&page, cx));
    answer(&backend, &grants, Ok(one.clone()), cx);
    assert!(!shut(&page, cx));
    let mode = page.read_with(cx, |page, _| page.mode.clone());
    mode.update(cx, |mode, cx| {
        mode.load_part("web", crate::models::project_parts::Which::Grants, cx)
    });
    cx.run_until_parked();
    answer(&backend, &grants, refused(500, "internal"), cx);
    assert!(drawn(cx, "project-memory-grant-0"), "the rows read last stay");
    assert!(drawn(cx, "project-memory-grants-error"));
    assert!(shut(&page, cx));
    let retry = cx.debug_bounds("project-memory-grants-retry").expect("Retry");
    cx.simulate_click(retry.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(waits(&backend, &grants), "Retry reads the grants again");
    answer(&backend, &grants, Ok(one), cx);
    assert!(!drawn(cx, "project-memory-grants-error"));
    assert!(!shut(&page, cx));
}

#[gpui_kit::test]
fn a_member_sees_no_bot_list_and_reads_no_grants(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "web", "name": "Web App", "role": "member", "ownerKind": "org"}]});
    general_with_memory(&workspace, &backend, list, cx);
    answer(
        &backend,
        &nexus_client::project_memory::memory("web"),
        memory_state(false),
        cx,
    );
    assert!(drawn(cx, "project-memory-state"), "the settings show");
    assert!(!drawn(cx, "project-memory-grants"));
    assert!(!waits(&backend, &nexus_client::project_memory::grants("web")));
}

#[gpui_kit::test]
fn a_gateway_without_grants_shows_no_list(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    general_with_memory(&workspace, &backend, seeded(), cx);
    answer(
        &backend,
        &nexus_client::project_memory::memory("web"),
        memory_state(true),
        cx,
    );
    answer(
        &backend,
        &nexus_client::project_memory::grants("web"),
        refused(404, "not_found"),
        cx,
    );
    assert!(drawn(cx, "project-memory-state"));
    assert!(!drawn(cx, "project-memory-grants"));
}
