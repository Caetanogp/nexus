use serde_json::json;

use super::{Mark, State, setups};
use crate::import_setup::Published;
use crate::skills::model::Skill;

fn skill(name: &str) -> Skill {
    Skill {
        id: format!("skl_{name}"),
        name: name.into(),
        description: "Does a thing.".into(),
        latest_version: 2,
        updated_at: "2026-12-14".into(),
    }
}

#[test]
fn only_setups_count_and_links_need_a_handle() {
    let value = json!({ "items": [
        { "kind": "setup", "slug": "review-pr", "handle": "ana" },
        { "kind": "theme", "slug": "dusk", "handle": "ana" },
        { "kind": "setup", "slug": "tidy", "handle": null },
    ]});
    let found = setups("https://nexus.inc/", &value);
    assert_eq!(found.len(), 2);
    assert_eq!(found["review-pr"].as_deref(), Some("https://nexus.inc/ana/review-pr"));
    assert_eq!(found["tidy"], None);
}

#[test]
fn a_gateway_without_the_catalog_hides_publish() {
    let state = State::default();
    assert_eq!(state.mark(&skill("review-pr")), Mark::Hidden);
}

#[test]
fn a_skill_whose_name_is_a_published_slug_is_published() {
    let state = State {
        setups: Some(setups(
            "https://nexus.inc",
            &json!({ "items": [{ "kind": "setup", "slug": "review-pr", "handle": "ana" }] }),
        )),
        ..State::default()
    };
    assert!(state.published(&skill("review-pr")));
    assert_eq!(state.mark(&skill("tidy")), Mark::Ready);
}

#[test]
fn a_press_moves_through_busy_to_live_or_failed() {
    let mut state = State {
        setups: Some(Default::default()),
        ..State::default()
    };
    let tidy = skill("tidy");
    state.started.insert(tidy.id.clone(), Published::Busy);
    assert_eq!(state.mark(&tidy), Mark::Busy);
    state.started.insert(tidy.id.clone(), Published::Failed("taken".into()));
    assert_eq!(state.mark(&tidy), Mark::Failed("taken".into()));
    state.started.insert(tidy.id.clone(), Published::Done(None));
    assert_eq!(state.mark(&tidy), Mark::Live(None));
}
