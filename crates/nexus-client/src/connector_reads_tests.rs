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
