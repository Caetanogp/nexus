use serde_json::json;

use super::*;

fn answer() -> Value {
    json!({
        "selected": "custom-mine",
        "imported": [
            { "id": "custom-mine", "theme": { "version": 1, "name": "  Mine  ", "dark": { "nx-bg": "#101820", "nx-fg": "#E8E8E8" } } },
            { "id": "custom-paper", "theme": { "version": 1, "name": "Paper copy", "light": { "nx-bg": "rgb(247 244 238)" } } },
        ],
        "version": 4,
    })
}

#[test]
fn the_picker_lists_nexus_the_built_ins_then_the_imported() {
    let account = Account::read(&answer()).expect("a record");
    let choices = account.choices();
    let ids: Vec<&str> = choices.iter().map(|choice| choice.id.as_str()).collect();
    assert_eq!(
        ids,
        ["nexus", "graphite", "paper", "harbor", "custom-mine", "custom-paper"]
    );
    assert_eq!(choices[0].theme, None);
    assert!(choices[1..].iter().all(|choice| choice.theme.is_some()));
    assert_eq!(choices[4].name, "Mine");
    assert!(account.worn().is_some_and(|theme| theme.dark.is_some()));
}

#[test]
fn a_save_sends_every_imported_theme_with_only_its_id_and_theme_in_the_stored_form() {
    let mut account = Account::read(&answer()).expect("a record");
    account.selected = "harbor".into();
    let body = account.body();
    assert_eq!(body["selected"], "harbor");
    let imported = body["imported"].as_array().expect("a list");
    assert_eq!(imported.len(), 2);
    assert!(
        imported
            .iter()
            .all(|entry| entry.as_object().is_some_and(|entry| entry.len() == 2))
    );
    // As the server stores it: a trimmed name, lower-case hex.
    assert_eq!(imported[0]["theme"]["name"], "Mine");
    assert_eq!(imported[0]["theme"]["dark"]["nx-fg"], "#e8e8e8");
    assert_eq!(imported[1]["theme"]["light"]["nx-bg"], "#f7f4ee");
    assert!(body.get("version").is_none());
}

#[test]
fn an_unknown_choice_is_not_offered() {
    let account = Account::read(&answer()).expect("a record");
    assert_eq!(account.theme_of("nexus"), Some(None));
    assert!(account.theme_of("paper").is_some_and(|theme| theme.is_some()));
    assert_eq!(account.theme_of("custom-nope"), None);
    assert_eq!(Account::read(&json!({ "imported": [] })), None);
    let bare = Account::read(&json!({ "selected": "nexus" })).expect("a record");
    assert_eq!(bare.choices().len(), 4);
    assert_eq!(bare.body(), json!({ "selected": "nexus", "imported": [] }));
}

#[test]
fn a_record_the_server_would_refuse_is_not_read() {
    let with = |theme: Value| json!({ "selected": "nexus", "imported": [{ "id": "custom-a", "theme": theme }] });
    // Grey on grey, no version, a name too long, an id the web never makes: the server keeps none of these.
    assert_eq!(
        Account::read(&with(
            json!({ "version": 1, "name": "Grey", "light": { "nx-bg": "#777777", "nx-fg": "#888888" } })
        )),
        None
    );
    assert_eq!(
        Account::read(&with(json!({ "name": "Old", "dark": { "nx-bg": "#101820" } }))),
        None
    );
    assert_eq!(
        Account::read(&with(
            json!({ "version": 1, "name": "x".repeat(60), "dark": { "nx-bg": "#101820" } })
        )),
        None
    );
    assert_eq!(
        Account::read(
            &json!({ "selected": "nexus", "imported": [{ "id": "graphite", "theme": { "version": 1, "name": "G", "dark": { "nx-bg": "#101820" } } }] })
        ),
        None
    );
}
