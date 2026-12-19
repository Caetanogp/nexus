use serde_json::json;

use super::*;

#[test]
fn a_page_of_slack_channels_reads_leniently_and_direct_messages_are_no_channels() {
    let page = read_slack_channels(&json!({
        "channels": [
            { "id": "C024BE91L", "name": "eng-alerts", "topic": "CI", "purpose": "", "is_private": false },
            { "id": "G0PRIVATE", "name": "ops", "is_private": true },
            { "id": "D0DIRECT", "name": "", "is_im": true },
            { "id": "G0GROUPDM", "name": "mpdm-a--b", "is_mpim": true },
            { "name": "no-id" },
            "not an object"
        ],
        "next": "cursor-2",
        "truncated": false,
        "missing_scopes": ["groups:read", 7]
    }));
    let kept: Vec<&str> = page
        .channels
        .iter()
        .filter(|channel| channel.is_channel())
        .map(|channel| channel.name.as_str())
        .collect();
    assert_eq!(kept, ["eng-alerts", "ops"]);
    assert_eq!(page.next.as_deref(), Some("cursor-2"));
    assert_eq!(page.missing_scopes, ["groups:read"]);
}

#[test]
fn a_page_of_linear_teams_reads_leniently() {
    let page = read_linear_teams(&json!({
        "teams": [
            { "id": "team_1", "key": "ENG", "name": "Engineering", "states": [{ "id": "s1", "name": "Todo" }] },
            { "id": "team_2", "key": 7, "name": "Ops" },
            "not an object"
        ],
        "next": null,
        "truncated": true
    }));
    let names: Vec<(&str, &str)> = page
        .teams
        .iter()
        .map(|team| (team.id.as_str(), team.key.as_str()))
        .collect();
    assert_eq!(names, [("team_1", "ENG"), ("team_2", "")]);
    assert_eq!((page.next, page.truncated), (None, Some(true)));
}
