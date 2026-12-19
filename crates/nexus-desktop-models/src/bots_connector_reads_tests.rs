use nexus_client::connector_reads::{LINEAR_TEAMS_READ, SLACK_CHANNELS_READ};

use super::*;

#[gpui_kit::test]
fn slack_channels_read_every_page_once_and_drop_direct_messages(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(json!({ "bots": [] })));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.load_slack_channels(cx));
    cx.run_until_parked();
    f.gateway.answer(
        SLACK_CHANNELS_READ,
        Ok(json!({ "channels": [{ "id": "C1", "name": "eng" }, { "id": "D1", "is_im": true }], "next": "p2" })),
    );
    cx.run_until_parked();
    f.gateway.answer(
        SLACK_CHANNELS_READ,
        Ok(json!({ "channels": [{ "id": "G2", "name": "ops", "is_private": true }], "next": null })),
    );
    cx.run_until_parked();
    let bodies: Vec<Value> = f
        .gateway
        .sent
        .borrow()
        .iter()
        .filter(|(_, path, _)| path == SLACK_CHANNELS_READ)
        .filter_map(|(_, _, body)| body.clone())
        .collect();
    assert_eq!(
        bodies,
        [json!({ "limit": 200 }), json!({ "limit": 200, "after": "p2" })]
    );
    f.bots.read_with(cx, |bots, _| {
        let ids: Vec<&str> = bots
            .slack_channels()
            .ready()
            .expect("read")
            .iter()
            .map(|channel| channel.id.as_str())
            .collect();
        assert_eq!(ids, ["C1", "G2"]);
    });
    assert!(f.take_events().contains(&BotsEvent::Connectors));

    f.bots.update(cx, |bots, cx| bots.load_slack_channels(cx));
    assert_eq!(
        f.gateway
            .paths()
            .iter()
            .filter(|path| *path == SLACK_CHANNELS_READ)
            .count(),
        2,
        "read once per organization"
    );
}

#[gpui_kit::test]
fn linear_teams_read_every_page(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.bots.update(cx, |bots, cx| bots.load_linear_teams(cx));
    cx.run_until_parked();
    f.gateway.answer(
        LINEAR_TEAMS_READ,
        Ok(json!({ "teams": [{ "id": "team_1", "key": "ENG", "name": "Engineering" }], "next": "p2" })),
    );
    cx.run_until_parked();
    f.gateway.answer(
        LINEAR_TEAMS_READ,
        Ok(json!({ "teams": [{ "id": "team_2", "key": "OPS", "name": "Ops" }] })),
    );
    cx.run_until_parked();
    let bodies: Vec<Value> = f
        .gateway
        .sent
        .borrow()
        .iter()
        .filter(|(_, path, _)| path == LINEAR_TEAMS_READ)
        .filter_map(|(_, _, body)| body.clone())
        .collect();
    assert_eq!(bodies, [json!({ "first": 50 }), json!({ "first": 50, "after": "p2" })]);
    f.bots.read_with(cx, |bots, _| {
        let ids: Vec<&str> = bots
            .linear_teams()
            .ready()
            .expect("read")
            .iter()
            .map(|team| team.id.as_str())
            .collect();
        assert_eq!(ids, ["team_1", "team_2"]);
    });
}

#[gpui_kit::test]
fn a_failed_slack_read_says_why_and_reads_again(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.bots.update(cx, |bots, cx| bots.load_slack_channels(cx));
    cx.run_until_parked();
    f.gateway.answer(SLACK_CHANNELS_READ, offline());
    cx.run_until_parked();
    f.bots
        .read_with(cx, |bots, _| assert!(matches!(bots.slack_channels(), Load::Failed(_))));
    f.bots.update(cx, |bots, cx| bots.load_slack_channels(cx));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.slack_channels(), &Load::Loading));
}
