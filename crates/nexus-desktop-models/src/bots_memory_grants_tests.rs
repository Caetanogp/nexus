//! A bot's grants on project memory, for its Overview. Shares `bots_tests.rs`'s fake Gateway.

use gpui_kit::TestAppContext;
use serde_json::json;

use super::*;

const GRANTS: &str = "/v1/bots/bot_a/memory/grants";

fn entered(cx: &mut TestAppContext) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.take_events();
    f
}

fn refused(status: u16) -> nexus_client::Result<Value> {
    let body = json!({ "error": { "code": "not_found", "message": "no" } }).to_string();
    Err(nexus_client::error::failed_answer(status, &body).into())
}

#[gpui_kit::test]
fn a_bot_s_grants_read_with_their_access_and_redraw_the_page(cx: &mut TestAppContext) {
    let f = entered(cx);
    f.bots.update(cx, |bots, cx| bots.load_memory_grants("bot_a", cx));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.memory_grants("bot_a"), &Load::Loading));
    f.gateway.answer(
        GRANTS,
        Ok(json!({ "grants": [
            { "botId": "bot_a", "projectId": "web", "read": true, "write": true },
            { "botId": "bot_a", "projectId": "api", "read": true, "write": false }
        ]})),
    );
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        let grants = bots.memory_grants("bot_a").ready().cloned().flatten().expect("read");
        let projects: Vec<&str> = grants.iter().map(|grant| grant.project_id.as_str()).collect();
        assert_eq!(projects, ["web", "api"]);
    });
    assert!(f.take_events().contains(&BotsEvent::MemoryGrants("bot_a".into())));
}

#[gpui_kit::test]
fn a_gateway_without_grants_reads_as_none_and_a_failure_says_why(cx: &mut TestAppContext) {
    for status in [404, 405] {
        let f = entered(cx);
        f.bots.update(cx, |bots, cx| bots.load_memory_grants("bot_a", cx));
        f.gateway.answer(GRANTS, refused(status));
        cx.run_until_parked();
        f.bots.read_with(cx, |bots, _| {
            assert_eq!(bots.memory_grants("bot_a"), &Load::Ready(None))
        });
    }
    let f = entered(cx);
    f.bots.update(cx, |bots, cx| bots.load_memory_grants("bot_a", cx));
    f.gateway.answer(GRANTS, refused(500));
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.memory_grants("bot_a"), Load::Failed(_)));
    });
}
