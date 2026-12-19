use serde_json::json;

use super::*;

#[test]
fn only_slack_channel_ids_count_as_ids() {
    for id in ["C024BE91L", "G0PRIVATE1"] {
        assert!(is_slack_id(id), "{id}");
    }
    for name in ["eng-alerts", "general", "c024be91l", "C", "D024BE91L", "#C024", ""] {
        assert!(!is_slack_id(name), "{name}");
    }
}

#[test]
fn a_filter_names_the_channel_id_and_the_mentions_only_when_asked() {
    assert_eq!(filter(" C1 ", false), json!({ "channel": "C1" }));
    assert_eq!(filter("C1", true), json!({ "channel": "C1", "kind": "mention" }));
    for mentions in [false, true] {
        assert_eq!(
            read(&filter("C1", mentions)),
            Some(Watch {
                channel: "C1".into(),
                mentions
            })
        );
    }
    assert_eq!(
        read(&json!({ "channel": "C1", "kind": "message" })).map(|w| w.mentions),
        Some(false)
    );
    assert_eq!(read(&json!({ "channel": "C1", "kind": "reaction" })), None);
    assert_eq!(read(&json!({ "channel": "C1", "user": "U1" })), None);
    assert_eq!(read(&json!({ "kind": "mention" })), None);
}

#[test]
fn a_row_names_the_channel_by_name_when_known() {
    let channels = [SlackChannel {
        id: "C1".into(),
        name: "eng".into(),
        ..Default::default()
    }];
    assert_eq!(title(&channel_label("C1", &channels), false), "A message in #eng");
    assert_eq!(title(&channel_label("C9", &channels), true), "An @-mention in #C9");
    assert_eq!(
        channel_label("eng-alerts", &[]),
        "#eng-alerts",
        "an old name shows as saved"
    );
}
