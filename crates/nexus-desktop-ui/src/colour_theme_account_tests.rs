use serde_json::json;

use super::*;

fn answer() -> Value {
    json!({
        "selected": "custom-mine",
        "imported": [
            { "id": "custom-mine", "theme": { "version": 1, "name": "  Mine  ", "dark": { "nx-bg": "#101820", "nx-fg": "#e8e8e8" } } },
            // Grey on grey: the app cannot wear it, but the account keeps it.
            { "id": "custom-grey", "theme": { "version": 1, "name": "Grey", "light": { "nx-bg": "#777777", "nx-fg": "#888888" } } },
            // Not an id web makes: dropped.
            { "id": "graphite", "theme": { "dark": { "nx-bg": "#101820" } } },
        ],
        "version": 4,
    })
}

#[test]
fn the_picker_lists_nexus_the_built_ins_then_the_imported_it_can_wear() {
    let account = Account::read(&answer()).expect("a record");
    let choices = account.choices();
    let ids: Vec<&str> = choices.iter().map(|choice| choice.id.as_str()).collect();
    assert_eq!(ids, ["nexus", "graphite", "paper", "harbor", "custom-mine"]);
    assert_eq!(choices[0].theme, None);
    assert!(choices[1..].iter().all(|choice| choice.theme.is_some()));
    assert_eq!(choices[4].name, "Mine");
    assert!(account.worn().is_some_and(|theme| theme.dark.is_some()));
}

#[test]
fn a_save_sends_every_imported_theme_with_only_its_id_and_theme() {
    let mut account = Account::read(&answer()).expect("a record");
    account.selected = "harbor".into();
    let body = account.body();
    assert_eq!(body["selected"], "harbor");
    let imported = body["imported"].as_array().expect("a list");
    // The one the app cannot wear is still sent, so the save does not drop it from the account.
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[1]["id"], "custom-grey");
    assert!(
        imported
            .iter()
            .all(|entry| entry.as_object().is_some_and(|entry| entry.len() == 2))
    );
    assert!(body.get("version").is_none());
}

#[test]
fn an_unknown_or_unwearable_choice_is_not_offered() {
    let account = Account::read(&answer()).expect("a record");
    assert_eq!(account.theme_of("nexus"), Some(None));
    assert!(account.theme_of("paper").is_some_and(|theme| theme.is_some()));
    assert_eq!(account.theme_of("custom-grey"), None);
    assert_eq!(account.theme_of("custom-nope"), None);
    assert_eq!(Account::read(&json!({ "imported": [] })), None);
    let bare = Account::read(&json!({ "selected": "nexus" })).expect("a record");
    assert_eq!(bare.choices().len(), 4);
    assert_eq!(bare.body(), json!({ "selected": "nexus", "imported": [] }));
}

#[test]
fn an_imported_theme_without_a_name_gets_a_plain_one() {
    let long = "x".repeat(60);
    let account = Account::read(&json!({
        "selected": "nexus",
        "imported": [
            { "id": "custom-a", "theme": { "dark": { "nx-bg": "#101820" } } },
            { "id": "custom-b", "theme": { "name": long, "dark": { "nx-bg": "#101820" } } },
        ],
    }))
    .expect("a record");
    let choices = account.choices();
    assert_eq!(choices[4].name, "Imported theme");
    assert_eq!(choices[5].name.chars().count(), 40);
}
