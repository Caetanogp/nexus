use std::collections::BTreeSet;

use nexus_importers::plan::Existing;
use nexus_importers::{Found, McpDraft, SkillDraft};
use serde_json::json;

use super::{Imported, Outcome, default_picks, imported, publish_body, published_link, server, setup_body};

fn skill() -> Imported {
    Imported {
        name: "pdf-tools".into(),
        description: "Fill PDFs".into(),
        id: "skl_1".into(),
        version: 3,
    }
}

#[test]
fn a_setup_publishes_one_skill_at_its_version() {
    assert_eq!(
        publish_body(&skill()),
        json!({
            "slug": "pdf-tools",
            "kind": "setup",
            "title": "pdf-tools",
            "summary": "Fill PDFs",
            "visibility": "public",
            "manifest": { "skills": [{ "id": "skl_1", "version": 3 }] },
        })
    );
}

#[test]
fn the_link_needs_a_handle() {
    let value = json!({ "handle": "maya", "slug": "pdf-tools" });
    assert_eq!(
        published_link("https://nexus.inc/", &value).as_deref(),
        Some("https://nexus.inc/maya/pdf-tools")
    );
    assert_eq!(
        published_link("https://nexus.inc", &json!({ "handle": null, "slug": "x" })),
        None
    );
}

#[test]
fn a_saved_skill_reads_its_id_and_version_from_either_shape() {
    let draft = SkillDraft {
        name: "pdf-tools".into(),
        description: "Fill PDFs".into(),
        content: String::new(),
    };
    let flat = imported(&draft, &json!({ "id": "skl_1", "latestVersion": 2 }));
    assert_eq!((flat.id.as_str(), flat.version), ("skl_1", 2));
    let nested = imported(&draft, &json!({ "skill": { "id": "skl_2", "version": 5 } }));
    assert_eq!((nested.id.as_str(), nested.version), ("skl_2", 5));
}

#[test]
fn an_imported_server_is_on_with_its_secrets_named_and_no_plugin() {
    let saved = server(McpDraft {
        name: "github".into(),
        command: Some("npx".into()),
        args: vec!["-y".into()],
        url: None,
        secrets: vec!["GITHUB_TOKEN".into()],
    });
    assert!(saved.enabled);
    assert_eq!(saved.secrets, vec!["GITHUB_TOKEN"]);
    assert_eq!(saved.plugin, None);
    nexus_desktop_mcp::mcp::check(&[saved]).expect("Settings takes it");
}

#[test]
fn rows_nexus_already_has_start_unpicked() {
    let row = |key: &str, name: &str| Found {
        key: key.into(),
        source: nexus_importers::Source::ClaudeCode,
        scope: nexus_importers::Scope::You,
        name: name.into(),
        origin: key.into(),
        item: nexus_importers::Item::Skill(SkillDraft {
            name: name.into(),
            description: String::new(),
            content: String::new(),
        }),
        notes: Vec::new(),
        picked: true,
    };
    let found = vec![row("a", "kept"), row("b", "present")];
    let existing = Existing {
        skills: vec!["present".into()],
        ..Existing::default()
    };
    assert_eq!(default_picks(&found, &existing), BTreeSet::from(["a".to_string()]));
}

#[test]
fn publish_as_a_setup_bundles_the_imported_skills_and_servers_without_values() {
    let outcome = Outcome {
        skills: vec![skill()],
        instructions: true,
        servers: vec!["github".into()],
        server_drafts: vec![McpDraft {
            name: "github".into(),
            command: Some("npx".into()),
            args: vec!["gh-mcp".into()],
            url: None,
            secrets: vec!["GITHUB_TOKEN".into()],
        }],
        problems: Vec::new(),
    };
    let (body, left) = setup_body(&outcome).expect("something to publish");
    assert!(left.is_empty());
    assert_eq!(
        body,
        json!({
            "slug": "my-setup",
            "kind": "setup",
            "title": "My setup",
            "summary": "My setup: 1 skill and 1 MCP server.",
            "visibility": "public",
            "manifest": {
                "skills": [{ "id": "skl_1", "version": 3 }],
                "mcpServers": [{ "name": "github", "transport": "stdio", "command": "npx", "args": ["gh-mcp"], "env": ["GITHUB_TOKEN"] }],
                "rules": [],
            },
        })
    );
}

#[test]
fn instructions_alone_publish_nothing() {
    let outcome = Outcome {
        instructions: true,
        ..Outcome::default()
    };
    assert!(setup_body(&outcome).is_none());
}
