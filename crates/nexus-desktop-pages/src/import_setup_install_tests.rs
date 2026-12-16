use nexus_desktop_core::install_link;
use nexus_importers::plan::Existing;
use serde_json::json;

use super::{Adding, Completion, Install, Item, Preview, complete};
use crate::Load;

#[test]
fn reads_an_item_from_the_catalog_answer() {
    let link = install_link::read("nexus://install/maya/kit").expect("test link");
    let mut value = fixture_value("setup", json!({"skills":[]}));
    value["owner"] = json!({"name":"Maya R."});
    let item = Item::legacy(value, &link).expect("setup");
    assert_eq!(item.by, "Maya R.");
    assert_eq!(item.snapshot.version, 3);
    assert!(item.installs_here());
    let bare = Item::legacy(fixture_value("theme", json!({})), &link).expect("theme");
    assert_eq!(bare.by, "maya");
    assert!(!bare.installs_here());
    assert!(Item::legacy(json!({"kind":"setup"}), &link).is_none());
}

#[test]
fn shows_what_adding_brings_only_for_a_setup() {
    let install = |kind: &str| catalog_fixture(kind, json!({ "rules": [{ "name": "Style", "content": "Short." }] }));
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
    let install = catalog_fixture(
        "mcp",
        json!({ "server": { "name": "sentry", "transport": "stdio", "command": "npx", "args": ["-y", "@sentry/mcp-server"], "env": ["SENTRY_ACCESS_TOKEN"] } }),
    );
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

fn fixture_value(kind: &str, manifest: serde_json::Value) -> serde_json::Value {
    let approval = match kind {
        "theme" => "none",
        "setup" if manifest.get("mcpServers").is_none() => "review",
        _ => "permissions",
    };
    json!({"handle":"maya","slug":"kit","title":"Example","kind":kind,"manifest":manifest,
        "approval":approval,"version":3,"contentHash":"abc","trust":"community"})
}

fn catalog_fixture(kind: &str, manifest: serde_json::Value) -> Install {
    let link = install_link::read("nexus://install/maya/kit").expect("test link");
    Install {
        item: Load::Ready(Item::legacy(fixture_value(kind, manifest), &link).expect("catalog fixture")),
        ..Install::loading(Ok(link), Preview::Open)
    }
}

#[test]
fn reserved_import_setup_keeps_valid_siblings_and_explains_exclusions() {
    let install = catalog_fixture(
        "setup",
        json!({"mcpServers":[
            {"name":"NEXUS","command":"nexus","args":["mcp"]},
            {"name":"docs","command":"docs"}
        ]}),
    );
    let contents = install.contents(&Existing::default()).unwrap();
    assert!(!contents.rows[0].adds);
    assert!(contents.rows[0].note.is_some());
    assert!(contents.rows[1].adds);
    assert_eq!(contents.plan.mcp_servers.len(), 1);
    assert_eq!(contents.plan.mcp_servers[0].name, "docs");
}

#[test]
fn reserved_import_offers_a_safe_name_before_consent() {
    for name in ["Nexus", "nexus__alias", "nexus_browser", "nexus_app_terminal"] {
        let install = catalog_fixture("mcp", json!({"server":{"name":name,"command":"nexus","args":["mcp"]}}));
        let offer = install.mcp(&Existing::default()).unwrap();
        assert!(offer.add_as.is_some());
        assert_eq!(offer.draft.name, name);
        let taken = Existing {
            mcp_servers: vec![offer.name().to_ascii_uppercase()],
            ..Default::default()
        };
        let next = install.mcp(&taken).unwrap();
        assert_ne!(offer.name(), next.name());
        for proposed in [offer, next] {
            let server = crate::import_setup::server(proposed.to_add());
            nexus_desktop_mcp::mcp::check(&[server]).expect("usable proposal");
        }
    }
}

#[test]
fn reserved_import_never_substitutes_a_different_manifest_after_review() {
    let reviewed = json!({"server":{"name":"nexus","command":"nexus","args":["mcp"]}});
    let link = install_link::read("nexus://install/maya/kit").expect("test link");
    let mut receipt = fixture_value("mcp", reviewed);
    let item = Item::legacy(receipt.clone(), &link).expect("legacy preview");
    receipt["first"] = json!(true);
    assert!(item.matches(&link, &receipt));
    assert!(!item.matches(&link, &json!({})));
    receipt["manifest"]["server"]["command"] = json!("other");
    assert!(!item.matches(&link, &receipt));
}

#[test]
fn renewed_review_does_not_accept_a_click_from_the_old_preview() {
    let mut old = catalog_fixture("setup", json!({"rules":[]}));
    let id = old.review_id;
    assert!(old.may_confirm(id));
    old.adding = Adding::Busy;
    assert!(!old.may_confirm(id));
    let mut renewed = Install::loading(old.link, Preview::Renew);
    assert!(!renewed.may_confirm(renewed.review_id));
    renewed.item = old.item;
    assert!(!renewed.may_confirm(id));
    assert!(renewed.values.is_empty());
    assert!(renewed.may_confirm(renewed.review_id));
}

#[test]
fn pending_link_waits_for_the_current_page_to_finish() {
    let mut pending = super::PendingInstall {
        url: Some("nexus://install/maya/first".into()),
        from_browse: false,
    };
    assert!(!pending.ready(true, true));
    pending.url = Some("nexus://install/maya/latest".into());
    assert!(!pending.ready(false, false));
    assert!(!pending.ready(true, true));
    assert!(pending.ready(true, false));
    let review = Install::loading(
        install_link::read(&pending.url.take().expect("latest link")),
        Preview::Open,
    );
    assert_eq!(review.link.as_ref().expect("valid link").item, "latest");
    assert!(!review.may_confirm(review.review_id));
    assert_eq!(review.adding, Adding::Idle);
    assert!(matches!(review.item, Load::Loading));
    assert!(!pending.ready(true, false));
}

#[test]
fn signed_out_and_stale_pages_drop_the_review_and_leave_the_link_for_a_new_page() {
    use crate::import_setup::same_account;

    for (owner, active) in [(None, None), (Some("old"), None), (Some("old"), Some("new"))] {
        let pending = super::PendingInstall {
            url: Some("nexus://install/maya/kit".into()),
            from_browse: false,
        };
        let old = catalog_fixture("mcp", json!({"server":{"name":"docs","command":"demo","env":["KEY"]}}));
        let id = old.review_id;
        let mut review = Some(old);
        let current = super::retain_review(&mut review, same_account(owner, active));
        assert!(review.is_none());
        assert!(!pending.ready(current, false));
        assert!(pending.ready(same_account(Some("new"), Some("new")), false));
        let fresh = Install::loading(install_link::read(&pending.url.expect("retained link")), Preview::Open);
        assert_ne!(fresh.review_id, id);
        assert!(fresh.values.is_empty());
        assert!(matches!(fresh.item, Load::Loading));
        assert!(!fresh.may_confirm(id));
    }
}

#[gpui_kit::test]
fn queued_preview_keeps_the_previous_result_without_copying_inputs_or_errors(cx: &mut gpui_kit::TestAppContext) {
    use super::{Outcome, Refusal, retain_review};

    let first = install_link::read("nexus://install/maya/kit?ref=private").expect("first link");
    let failed = Outcome {
        problems: vec!["private".into()],
        ..Outcome::default()
    };
    for (result, expected) in [
        (
            Ok(Outcome {
                servers: vec!["private".into()],
                ..Outcome::default()
            }),
            "Added maya/kit.",
        ),
        (
            Ok(Outcome {
                instructions: true,
                ..failed.clone()
            }),
            "Added part of maya/kit.",
        ),
        (Ok(failed), "Could not add maya/kit."),
        (Err(Refusal::Stop("private".into())), "Could not verify maya/kit."),
        (Err(Refusal::Renew), "Review maya/kit again."),
    ] {
        let next = cx.update(|cx| {
            super::hand_over("nexus://install/maya/skipped", cx);
            assert!(super::PendingInstall::take(true, true, cx).is_none());
            super::hand_over_from_browse("nexus://install/maya/latest", cx);
            let old = Install::loading(Ok(first.clone()), Preview::Open);
            let id = old.review_id;
            let mut stale = Some(Install::loading(Ok(first.clone()), Preview::Open));
            let stale_id = stale.as_ref().expect("review").review_id;
            assert!(matches!(
                complete(&mut stale, false, stale_id, Err(Refusal::Renew), || {
                    super::PendingInstall::take(true, false, cx)
                }),
                Completion::Ignore
            ));
            assert!(stale.is_none());
            let Completion::Preview(next) = complete(&mut Some(old), true, id, result, || {
                super::PendingInstall::take(true, false, cx)
            }) else {
                panic!("queued preview")
            };
            assert!(super::PendingInstall::take(true, false, cx).is_none());
            next
        });
        assert!(next.mode == Preview::Open);
        assert!(next.from_browse);
        let notice = next.previous.as_deref().expect("previous result");
        assert!(notice.starts_with(expected), "{notice}");
        assert!(!notice.contains("private"));
        assert_eq!(next.link.as_ref().expect("next link").item, "latest");
        assert!(next.values.is_empty());
        assert!(matches!(next.item, Load::Loading));
        assert!(!next.may_confirm(next.review_id));
        let mut review = Some(next);
        assert!(!retain_review(&mut review, false));
        assert!(review.is_none());
    }
}

#[gpui_kit::test]
fn renewal_retains_the_previous_notice_even_if_the_preview_fails(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AppContext;
    cx.update(|cx| gpui_kit::init(cx));
    let input = cx.add_empty_window().update(|window, cx| {
        cx.new(|cx| {
            let mut input = super::InputState::new(window, cx).masked(true);
            input.set_value("private", window, cx);
            input
        })
    });
    let mut old = catalog_fixture("mcp", json!({"server":{"name":"docs","command":"demo"}}));
    old.values.push(("KEY".into(), input));
    old.from_browse = true;
    old.previous = Some("Added maya/first.".into());
    old.adding = Adding::Busy;
    let id = old.review_id;
    let Completion::Preview(mut next) = complete(&mut Some(old), true, id, Err(super::Refusal::Renew), || None) else {
        panic!("renewal")
    };
    assert!(next.mode == Preview::Renew);
    assert!(next.from_browse);
    assert_ne!(id, next.review_id);
    assert!(next.values.is_empty());
    assert_eq!(next.previous.as_deref(), Some("Added maya/first."));
    next.apply_preview(Err("Preview failed".into()));
    assert!(matches!(next.item, Load::Failed(_)));
    assert!(!next.may_confirm(id));
    assert_eq!(next.previous.as_deref(), Some("Added maya/first."));
}

#[gpui_kit::test]
fn saved_skill_and_excluded_server_report_partial_success(cx: &mut gpui_kit::TestAppContext) {
    use crate::gateway::account::AccountGateway;
    use futures::FutureExt;
    let executor = cx.update(|cx| cx.background_executor().clone());
    for name in ["nexus", &"private".repeat(12), ""] {
        let servers = json!([{"name":name,"command":"private"}]);
        let only = catalog_fixture("setup", json!({"mcpServers":servers}));
        let plan = only.contents(&Existing::default()).expect("setup").plan;
        assert!(plan.is_empty());
        assert_eq!(plan.skipped.len(), 1);
        let mut review = catalog_fixture(
            "setup",
            json!({"skills":[{"name":"docs","content":"Read this."}],"mcpServers":servers}),
        );
        let plan = review.contents(&Existing::default()).expect("setup").plan;
        assert_eq!(plan.skills.len(), 1);
        assert!(plan.mcp_servers.is_empty());
        let backend = crate::skills_test_backend::BackendFixture::new();
        let gateway = AccountGateway::fixture(backend.clone());
        let mut save = std::pin::pin!(crate::import_setup::save(plan, &gateway, &executor));
        assert!(save.as_mut().now_or_never().is_none());
        backend
            .take(nexus_client::skills::SKILLS)
            .answer
            .send(Ok(json!({"id":"skill"})))
            .expect("skill response");
        let outcome = save.now_or_never().expect("saved");
        assert_eq!(outcome.skills.len(), 1);
        assert!(outcome.problems.is_empty());
        assert_eq!(outcome.skipped.len(), 1);
        assert_eq!(outcome.skipped[0].0, "MCP server");
        assert!(!outcome.skipped[0].1.contains("private"));
        review.adding = Adding::Busy;
        let id = review.review_id;
        let Completion::Preview(next) = complete(&mut Some(review), true, id, Ok(outcome), || {
            Some(("nexus://install/maya/next".into(), false))
        }) else {
            panic!("next preview")
        };
        assert!(next.previous.expect("notice").starts_with("Added part of maya/kit."));
    }
}
