use nexus_desktop_core::install_link;
use nexus_importers::plan::Existing;
use serde_json::json;

use super::{Adding, Install, Item};
use crate::Load;

#[test]
fn reads_an_item_from_the_catalog_answer() {
    let value = json!({
        "id": "itm_1", "handle": "maya", "slug": "review-kit", "kind": "setup", "title": "Review kit",
        "summary": "Skills for reviews.", "trust": "community", "version": 3, "updatedAt": "",
        "owner": { "handle": "maya", "kind": "person", "name": "Maya R." },
        "manifest": { "skills": [] }
    });
    let item = Item::of(&value).expect("test value");
    assert_eq!(item.by, "Maya R.");
    assert_eq!(item.version, 3);
    assert!(item.installs_here());
    let bare = json!({ "title": "Mono", "kind": "theme", "owner": { "handle": "sam", "name": " " } });
    let bare = Item::of(&bare).expect("test value");
    assert_eq!(bare.by, "sam");
    assert!(!bare.installs_here());
    assert!(Item::of(&json!({ "kind": "setup" })).is_none());
}

#[test]
fn shows_what_adding_brings_only_for_a_setup() {
    let link = install_link::read("nexus://install/maya/kit").expect("test value");
    let item = |kind: &str| Item {
        kind: kind.into(),
        title: "Kit".into(),
        summary: String::new(),
        by: String::new(),
        trust: String::new(),
        version: 1,
        manifest: json!({ "rules": [{ "name": "Style", "content": "Short." }] }),
    };
    let install = |kind: &str| Install {
        link: Ok(link.clone()),
        item: Load::Ready(item(kind)),
        adding: Adding::Idle,
        values: Vec::new(),
    };
    let contents = install("setup").contents(&Existing::default()).expect("test value");
    assert_eq!(contents.rows.len(), 1);
    assert!(
        contents
            .plan
            .instructions
            .expect("test value")
            .starts_with("## From maya/kit: Style")
    );
    assert!(install("theme").contents(&Existing::default()).is_none());
}

#[test]
fn an_mcp_item_installs_here_as_one_server() {
    let link = install_link::read("nexus://install/nexus/sentry").expect("test value");
    let item = Item::of(&json!({
        "kind": "mcp", "title": "Sentry", "owner": { "handle": "nexus" },
        "manifest": { "server": { "name": "sentry", "transport": "stdio", "command": "npx", "args": ["-y", "@sentry/mcp-server"], "env": ["SENTRY_ACCESS_TOKEN"] } }
    }))
    .expect("test value");
    assert!(item.installs_here());
    let install = Install {
        link: Ok(link),
        item: Load::Ready(item),
        adding: Adding::Idle,
        values: Vec::new(),
    };
    assert!(install.contents(&Existing::default()).is_none(), "not a setup");
    let offer = install.mcp(&Existing::default()).expect("test value");
    assert_eq!(offer.name(), "sentry");
    assert_eq!(offer.draft.secrets, ["SENTRY_ACCESS_TOKEN"]);
    let taken = Existing {
        mcp_servers: vec!["sentry".into()],
        ..Existing::default()
    };
    assert_eq!(install.mcp(&taken).expect("test value").name(), "sentry-2");
}
