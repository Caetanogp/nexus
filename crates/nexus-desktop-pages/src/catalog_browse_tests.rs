use serde_json::json;

use std::collections::BTreeSet;

use super::{
    Card, Load, Problem, ROW, Section, cards, explore, installs, kind_probe, list_path, offered_kinds, sections,
    trust_mark,
};

fn card(handle: &str, slug: &str) -> Card {
    Card {
        handle: handle.into(),
        slug: slug.into(),
        kind: "setup".into(),
        title: slug.into(),
        summary: String::new(),
        trust: "community".into(),
        installs: None,
        note: None,
    }
}

fn many(prefix: &str, count: usize) -> Vec<Card> {
    (0..count).map(|n| card("maya", &format!("{prefix}-{n}"))).collect()
}

fn titles(sections: &[Section]) -> Vec<&'static str> {
    sections.iter().map(|section| section.title).collect()
}

#[test]
fn reads_cards_and_drops_the_ones_that_name_no_item() {
    let value = json!({ "items": [
        { "handle": "maya", "slug": "review-kit", "kind": "setup", "title": "Review kit", "summary": "Reviews.",
          "trust": "verified", "version": 2, "installs": 1234, "updatedAt": "2026-12-14T00:00:00Z" },
        { "handle": "nexus", "slug": "sentry", "kind": "mcp", "title": "Sentry", "trust": "nexus", "installs": null,
          "note": "Errors in your chat." },
        { "handle": "", "slug": "x", "title": "No owner" },
        { "handle": "sam", "slug": "y", "title": " " }
    ], "nextCursor": "24" });
    let list = cards(&value);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].byline(), "By maya · 1.2k installs");
    assert_eq!(list[0].install_link(), "nexus://install/maya/review-kit");
    assert_eq!(list[1].byline(), "By nexus");
    assert_eq!(list[1].note.as_deref(), Some("Errors in your chat."));
    assert!(cards(&json!({ "error": {} })).is_empty());
}

#[test]
fn rounds_install_counts_as_the_public_sees_them() {
    assert_eq!(installs(1), "1 install");
    assert_eq!(installs(48), "48 installs");
    assert_eq!(installs(999), "999 installs");
    assert_eq!(installs(1_000), "1k installs");
    assert_eq!(installs(1_299), "1.2k installs");
    assert_eq!(installs(12_900), "12k installs");
    assert_eq!(installs(3_000_000), "3M installs");
    assert_eq!(installs(2_450_000), "2.4M installs");
}

#[test]
fn shows_the_nexus_and_verified_marks_only() {
    assert_eq!(trust_mark("nexus"), Some("Nexus"));
    assert_eq!(trust_mark("verified"), Some("Verified"));
    assert_eq!(trust_mark("community"), None);
    assert_eq!(trust_mark(""), None);
}

#[test]
fn builds_the_list_read_from_the_filters() {
    assert_eq!(
        list_path("installs", None, "", None),
        "/v1/catalog?sort=installs&limit=24"
    );
    assert_eq!(
        list_path("installs", Some("mcp"), "  rust & go ", Some("24")),
        "/v1/catalog?sort=installs&kind=mcp&q=rust+%26+go&limit=24&cursor=24"
    );
    let long = "a".repeat(140);
    assert!(list_path("recent", None, &long, None).contains(&format!("q={}&", "a".repeat(100))));
}

#[test]
fn a_big_catalog_shows_picks_then_most_installed_then_new_each_item_once() {
    let picks = vec![card("maya", "pop-0")];
    let popular = many("pop", 10);
    let mut newest = many("new", 8);
    newest.insert(0, card("maya", "pop-1"));
    let out = sections(picks, popular, newest);
    assert_eq!(titles(&out), ["Staff picks", "Most installed", "New and updated"]);
    assert_eq!(out[1].cards.len(), ROW);
    assert_eq!(out[1].cards[0].slug, "pop-1", "a pick is not repeated");
    assert!(out[2].cards.iter().all(|card| card.slug.starts_with("new-")));
    assert_eq!(out[2].cards.len(), ROW);
}

#[test]
fn a_small_catalog_shows_picks_and_one_list_of_the_rest() {
    let out = sections(vec![card("maya", "a")], many("a", 3), many("a", 3));
    assert_eq!(titles(&out), ["Staff picks", "Everything"]);
    let slugs: Vec<&str> = out[1].cards.iter().map(|card| card.slug.as_str()).collect();
    assert_eq!(slugs, ["a-0", "a-1", "a-2"]);
    assert!(sections(vec![], vec![], vec![]).is_empty());
}

#[test]
fn explore_works_without_picks_and_fails_only_when_both_lists_fail() {
    let list = json!({ "items": [{ "handle": "maya", "slug": "kit", "title": "Kit" }] });
    let without_picks = explore(Err(Problem::Off), Ok(list.clone()), Err(Problem::Offline));
    let Load::Ready(out) = without_picks else {
        panic!("Explore shows the list it has")
    };
    assert_eq!(titles(&out), ["Everything"]);
    match explore(Ok(list), Err(Problem::Off), Err(Problem::Off)) {
        Load::Failed(why) => assert_eq!(why.as_ref(), "This Gateway has no catalog yet."),
        _ => panic!("no list read means no Explore"),
    }
    match explore(Err(Problem::Offline), Err(Problem::Offline), Err(Problem::Offline)) {
        Load::Failed(why) => assert!(why.contains("could not be reached")),
        _ => panic!("offline is said"),
    }
}

#[test]
fn an_older_gateway_that_refuses_a_kind_loses_only_that_filter() {
    let all: Vec<&str> = offered_kinds(&BTreeSet::new())
        .into_iter()
        .map(|(_, label)| label)
        .collect();
    assert_eq!(all, ["All", "Setups", "MCP servers", "Themes", "Bots"]);
    let without: Vec<&str> = offered_kinds(&BTreeSet::from(["mcp"]))
        .into_iter()
        .map(|(_, label)| label)
        .collect();
    assert_eq!(without, ["All", "Setups", "Themes", "Bots"]);
    assert_eq!(kind_probe("mcp"), "/v1/catalog?kind=mcp&limit=1");
}
