use super::*;

fn notice(body: serde_json::Value) -> Option<Notice> {
    Notice::parse(&body.to_string())
}

#[test]
fn a_message_alone_shows_to_everyone_with_the_channels_download_page() {
    let notice = notice(serde_json::json!({ "message": "Nexus 0.11.4 fixes updates." })).expect("valid");
    for (installed, on, url) in [
        ("0.11.3", vec![Channel::Stable], DOWNLOAD_PAGE),
        ("0.12.0-beta.1", vec![Channel::Beta], BETA_DOWNLOAD_PAGE),
    ] {
        let shown = notice.shown(installed, &on).expect("shown");
        assert_eq!(shown.text, "Nexus 0.11.4 fixes updates.");
        assert_eq!(shown.url, url);
        assert!(!shown.required);
    }
}

#[test]
fn below_the_minimum_the_notice_says_the_app_must_be_updated() {
    let notice = notice(serde_json::json!({
        "message": "Download it from nexus.inc.",
        "url": "https://nexus.inc/download",
        "min_version": "0.11.4",
        "channels": ["stable"],
    }))
    .expect("valid");
    let shown = notice.shown("0.11.3", &[Channel::Stable]).expect("shown");
    assert!(shown.required);
    assert_eq!(
        shown.text,
        "This version of Nexus (0.11.3) must be updated to 0.11.4 or later. Download it from nexus.inc."
    );
    assert_eq!(shown.url, "https://nexus.inc/download");
    // 0.11.4-beta.N sorts below 0.11.4, so a build on stable's list is still told.
    assert!(
        notice
            .shown("0.11.4-beta.2", &[Channel::Stable])
            .expect("shown")
            .required
    );
    // At or above the minimum, or on another channel, nothing shows.
    assert_eq!(notice.shown("0.11.4", &[Channel::Stable]), None);
    assert_eq!(notice.shown("0.12.0-beta.1", &[Channel::Beta]), None);
}

#[test]
fn the_retired_internal_channel_is_skipped_not_an_error() {
    // A name that is no longer a channel leaves the rest of the notice readable.
    let both = notice(serde_json::json!({ "message": "Hi", "channels": ["internal", "stable"] })).expect("valid");
    assert_eq!(both.channels, vec![Channel::Stable]);
    assert!(both.shown("0.11.3", &[Channel::Stable]).is_some());
    assert_eq!(both.shown("0.12.0-beta.1", &[Channel::Beta]), None);
    // A notice for no remaining channel still reads, and is for no build. An empty list would mean every build.
    let only = notice(serde_json::json!({ "message": "Hi", "channels": ["internal"] })).expect("valid");
    assert!(only.retired_only);
    for (installed, on) in [("0.11.3", Channel::Stable), ("0.12.0-beta.1", Channel::Beta)] {
        assert_eq!(only.shown(installed, &[on]), None);
    }
}

#[test]
fn a_bad_file_shows_nothing() {
    for body in [
        "",
        "not json",
        "[]",
        r#"{"message": ""}"#,
        r#"{"message": "   "}"#,
        r#"{"message": 3}"#,
        r#"{"url": "https://nexus.inc"}"#,
        r#"{"message": "two\nlines"}"#,
        r#"{"message": "Hi", "min_version": "soon"}"#,
        r#"{"message": "Hi", "min_version": 4}"#,
        r#"{"message": "Hi", "channels": ["nightly"]}"#,
        r#"{"message": "Hi", "channels": "internal"}"#,
        r#"{"message": "Hi", "url": "http://nexus.inc/download"}"#,
        r#"{"message": "Hi", "url": "https://evil.example/download"}"#,
        r#"{"message": "Hi", "url": "https://nexus.inc@evil.example/"}"#,
        r#"{"message": "Hi", "url": "https://nexus.inc.evil.example/"}"#,
        r#"{"message": "Hi", "url": "https://nexus.inc:8443/"}"#,
        r#"{"message": "Hi", "url": "https://github.com/someone/nexus"}"#,
        r#"{"message": "Hi", "url": "https://github.com/nexus-xyz/nexus-other"}"#,
        r#"{"message": "Hi", "url": "https://NEXUS.inc/"}"#,
    ] {
        assert_eq!(Notice::parse(body), None, "{body}");
    }
    let long = "a".repeat(MAX_MESSAGE + 1);
    assert_eq!(notice(serde_json::json!({ "message": long })), None);
    let padded = format!(r#"{{"message": "Hi", "pad": "{}"}}"#, "a".repeat(MAX_BYTES));
    assert_eq!(Notice::parse(&padded), None);
}

#[test]
fn allowed_links_and_unknown_fields() {
    for url in [
        "https://nexus.inc",
        "https://nexus.inc/download",
        "https://downloads.nexus.inc/desktop/stable/latest.json",
        "https://github.com/nexus-xyz/nexus",
        "https://github.com/nexus-xyz/nexus/releases",
    ] {
        let parsed = notice(serde_json::json!({ "message": "Hi", "url": url, "later": { "field": true } }));
        assert_eq!(parsed.and_then(|n| n.url).as_deref(), Some(url));
    }
    let leading_v = notice(serde_json::json!({ "message": "Hi", "min_version": "v0.11.4", "channels": [] }));
    let leading_v = leading_v.expect("valid");
    assert_eq!(leading_v.min_version, Some(Version::new(0, 11, 4)));
    assert!(leading_v.channels.is_empty());
}

/// The cases `packaging/notice.py` is tested on: the publisher refuses exactly the files the app would not show.
#[test]
fn the_app_agrees_with_the_publisher_on_every_shared_case() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../apps/desktop/packaging/testdata/notice-cases.json"
    ))
    .expect("cases");
    let cases = cases["cases"].as_array().expect("a list");
    assert!(cases.len() > 10);
    for case in cases {
        let file = case["file"].to_string();
        assert_eq!(
            Notice::parse(&file).is_some(),
            case["show"].as_bool().expect("show"),
            "{file}"
        );
    }
}
