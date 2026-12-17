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
fn reserved_identity_rejects_setup_and_install_at_the_save_boundary() {
    let draft = McpDraft {
        name: "nexus".into(),
        command: Some("nexus".into()),
        args: vec!["mcp".into()],
        url: None,
        secrets: vec![],
    };
    let manifest = json!({"server":{"name":"Nexus_Browser","transport":"stdio","command":"browser"}});
    let offer = nexus_importers::catalog::mcp_item(&manifest, &Existing::default()).expect("offer");
    for candidate in [draft, offer.to_add()] {
        assert!(nexus_desktop_mcp::mcp::check(&[server(candidate)]).is_err());
    }
}

#[test]
fn reserved_import_excludes_cli_and_aliases_even_when_selected() {
    let found = ["nExUs", "nexus_app_terminal", "nexus_browser", "nexus__fake", "notes"].map(|name| Found {
        key: format!("source/{name}"),
        source: nexus_importers::Source::ClaudeCode,
        scope: nexus_importers::Scope::You,
        name: name.into(),
        origin: "fixture".into(),
        notes: vec![],
        picked: true,
        item: nexus_importers::Item::Mcp(McpDraft {
            name: name.into(),
            command: Some("nexus".into()),
            args: vec!["mcp".into()],
            secrets: vec![],
            url: None,
        }),
    });
    let existing = Existing::default();
    let all = found.iter().map(|row| row.key.clone()).collect();
    let plan = super::selected_plan(&found, &all, &existing);
    let keys: Vec<_> = plan.skipped.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "source/nExUs",
            "source/nexus_app_terminal",
            "source/nexus_browser",
            "source/nexus__fake"
        ]
    );
    assert_eq!(plan.mcp_servers.len(), 1);
    assert_eq!(plan.mcp_servers[0].name, "notes");
    assert_eq!(
        default_picks(&found, &existing),
        BTreeSet::from(["source/notes".into()])
    );
}

#[test]
fn allocated_suffix_keeps_valid_siblings_at_the_name_limit() {
    for len in [57, 58, 64] {
        let name = "a".repeat(len);
        let found = [name.as_str(), name.as_str(), "notes"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Found {
                key: i.to_string(),
                source: nexus_importers::Source::ClaudeCode,
                scope: nexus_importers::Scope::You,
                name: name.into(),
                origin: "fixture".into(),
                notes: vec![],
                picked: true,
                item: nexus_importers::Item::Mcp(McpDraft {
                    name: name.into(),
                    command: Some("srv".into()),
                    args: vec![],
                    secrets: vec![],
                    url: None,
                }),
            })
            .collect::<Vec<_>>();
        let existing = Existing::default();
        let plan = super::selected_plan(&found, &default_picks(&found, &existing), &existing);
        let servers: Vec<_> = plan.mcp_servers.into_iter().map(server).collect();
        nexus_desktop_mcp::mcp::check(&servers).expect("the whole batch must save");
        assert_eq!(servers[0].name, name);
        assert_eq!(servers.last().unwrap().name, "notes");
        assert_eq!(servers.len(), if len == 57 { 3 } else { 2 });
        assert_eq!(plan.skipped.len(), if len == 57 { 0 } else { 1 });
        if len > 57 {
            assert_eq!(plan.skipped[0].0, format!("{name}-claude"));
        }
    }
}

#[tokio::test]
async fn queued_server_commit_checks_the_account_when_it_runs() {
    use crate::backend::{AccountCredential, ExecutionAuthority, SESSION_AUTH_TRANSITION};
    use crate::gateway::account::AccountGateway;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    let epoch = Arc::new(AtomicU64::new(1));
    let gateway = AccountGateway::for_credential(
        crate::skills_test_backend::BackendFixture::new(),
        AccountCredential::SignedIn(ExecutionAuthority::from_read(epoch.clone(), 1)),
    )
    .expect("current account");
    super::commit_servers(gateway.clone(), || {
        assert!(SESSION_AUTH_TRANSITION.try_write().is_err());
        Ok(())
    })
    .await
    .expect("current account saves");
    let queued = super::commit_servers(gateway, || panic!("stale settings or credential write"));
    {
        let _transition = SESSION_AUTH_TRANSITION.write().expect("switch accounts");
        epoch.store(2, Ordering::SeqCst);
    }
    assert!(queued.await.is_err());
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
        ..Outcome::default()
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
