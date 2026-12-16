use super::*;
use serde_json::json;

fn answer(extra: Value) -> Message {
    let mut body = json!({ "kind": "answer", "text": "Here it is." });
    for (key, value) in extra.as_object().expect("an object") {
        body[key] = value.clone();
    }
    serde_json::from_value(body).expect("an answer")
}

fn contact(id: &str, given: &str, family: &str, phones: &[(&str, &str)]) -> DeviceContact {
    DeviceContact {
        id: id.into(),
        given_name: given.into(),
        family_name: family.into(),
        nickname: String::new(),
        phones: phones
            .iter()
            .map(|(label, number)| (label.to_string(), number.to_string()))
            .collect(),
    }
}

fn text(to: &str, words: &str, invite: bool) -> AgentText {
    AgentText {
        to: to.into(),
        text: words.into(),
        invite,
    }
}

#[test]
fn reads_text_cards_strictly_as_the_kit_does() {
    let message = answer(json!({ "texts": [
        { "to": "  Ana \n Lima ", "text": " The demo works \n" },
        { "to": "ana lima", "text": "The demo works" },
        { "to": "Bruno", "text": "Try Nexus with me", "invite": true },
        { "to": "", "text": "No one" },
        { "to": "Carla", "text": "" },
        { "to": "Dan", "text": "bell\u{7}" },
        { "to": "Eve", "text": "x".repeat(TEXT_CHARS + 1) },
        { "to": 3, "text": "x" },
        "not an object",
        { "to": "Fay", "text": "Fourth" },
        { "to": "Gus", "text": "Fifth" },
    ]}));
    assert_eq!(
        answer_texts(&message),
        vec![
            text("Ana Lima", "The demo works", false),
            text("Bruno", "Try Nexus with me", true),
            text("Fay", "Fourth", false),
        ]
    );
    let long = "x".repeat(TEXT_TO_CHARS + 20);
    let cut = answer_texts(&answer(json!({ "texts": [{ "to": long, "text": "hi" }] })));
    assert_eq!(cut[0].to.chars().count(), TEXT_TO_CHARS);
}

#[test]
fn an_answer_without_texts_has_no_cards() {
    assert!(answer_texts(&answer(json!({}))).is_empty());
    assert!(answer_texts(&answer(json!({ "texts": {} }))).is_empty());
    let notice: Message = serde_json::from_value(json!({ "kind": "notice", "text": "x" })).expect("a notice");
    assert!(answer_texts(&notice).is_empty());
}

#[test]
fn ranks_the_whole_name_then_the_first_name_then_word_starts() {
    assert_eq!(name_score("Ana", "ana"), 3);
    assert_eq!(name_score("Ana Lima", "Ana"), 2);
    assert_eq!(name_score("Anabel Ruiz", "Ana"), 1);
    assert_eq!(name_score("Ana Lima", "an li"), 1);
    assert_eq!(name_score("Bruno", "Ana"), 0);
    assert_eq!(name_score("", "Ana"), 0);
    assert_eq!(name_score("Ana", "  "), 0);
}

#[test]
fn ignores_accents_case_and_spaces() {
    assert_eq!(name_score("José Núñez", "jose  nunez"), 3);
    assert_eq!(folded("  ÁNGEL   Çelik "), "angel celik");
}

#[test]
fn keeps_only_contacts_with_a_number_best_first() {
    let ana = contact(
        "1",
        "Ana",
        "Lima",
        &[("_$!<Mobile>!$_", "+1 (555) 010-2000"), ("work", "+1 555 010 2000")],
    );
    let anabel = contact("2", "Anabel", "Ruiz", &[("home", "+52 55 1234 5678")]);
    let no_phone = contact("3", "Ana", "", &[]);
    let exact = contact("4", "Ana", "", &[("", "+34 600 000 000")]);
    let ids: Vec<String> = contact_matches(&[anabel, ana, no_phone, exact], "Ana")
        .into_iter()
        .map(|found| found.id)
        .collect();
    assert_eq!(ids, ["4", "1", "2"]);
}

#[test]
fn a_nickname_finds_the_contact_under_its_full_name() {
    let mut bob = contact("1", "Robert", "Stone", &[("mobile", "555 0100")]);
    bob.nickname = "Bob".into();
    let found = contact_matches(&[bob], "bob");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Robert Stone");
}

#[test]
fn lists_at_most_five_matches() {
    let many: Vec<DeviceContact> = (0..8)
        .map(|n| contact(&n.to_string(), "Ana", &format!("N{n}"), &[("mobile", "555 0100")]))
        .collect();
    assert_eq!(contact_matches(&many, "Ana").len(), MAX_MATCHES);
}

#[test]
fn lists_a_number_once_with_its_label_as_people_read_it() {
    let ana = contact(
        "1",
        "Ana",
        "Lima",
        &[
            ("_$!<Mobile>!$_", "+1 (555) 010-2000"),
            ("work", "+1 555 010 2000"),
            ("x", "  "),
        ],
    );
    assert_eq!(
        phone_choices(&ana),
        vec![PhoneChoice {
            label: "mobile".into(),
            number: "+1 (555) 010-2000".into()
        }]
    );
    assert_eq!(phone_label(""), "phone");
    assert_eq!(phone_label("_$!<HomeFAX>!$_"), "homefax");
}

#[test]
fn a_contact_without_names_reads_by_its_nickname() {
    let mut only = contact("1", "", "", &[("mobile", "1")]);
    only.nickname = "Pepe".into();
    assert_eq!(contact_name(&only), "Pepe");
}

#[test]
fn sends_a_text_as_nexus_wrote_it() {
    assert_eq!(
        text_to_send(&text("Ana", "Running late", false), Some("https://nexus.inc/r/x")),
        ("Running late".to_string(), false)
    );
}

#[test]
fn adds_the_referral_link_to_an_invitation_once() {
    let card = text("Ana", "Try Nexus with me", true);
    assert_eq!(
        text_to_send(&card, Some("https://nexus.inc/r/x")).0,
        "Try Nexus with me\n\nhttps://nexus.inc/r/x"
    );
    let has = text("Ana", "Join: https://nexus.inc/r/x", true);
    assert_eq!(
        text_to_send(&has, Some("https://nexus.inc/r/x")).0,
        "Join: https://nexus.inc/r/x"
    );
}

#[test]
fn says_when_an_invitation_has_no_link_to_add() {
    let card = text("Ana", "Try Nexus", true);
    assert_eq!(text_to_send(&card, None), ("Try Nexus".to_string(), true));
    assert_eq!(text_to_send(&card, Some("")), ("Try Nexus".to_string(), true));
}

#[test]
fn names_the_card_with_the_verb_first() {
    assert_eq!(text_card_title(&text("Ana", "x", true)), "Invite Ana to Nexus");
    assert_eq!(text_card_title(&text("Ana", "x", false)), "Text Ana");
}

#[test]
fn the_messages_link_carries_the_number_and_the_exact_text() {
    assert_eq!(
        messages_url(
            Some("+1 (555) 010-2000"),
            "The demo works & more\n\nhttps://nexus.inc/r/x"
        ),
        "sms:+15550102000&body=The%20demo%20works%20%26%20more%0A%0Ahttps%3A%2F%2Fnexus.inc%2Fr%2Fx"
    );
    assert_eq!(messages_url(Some("555 0100"), "hi"), "sms:5550100&body=hi");
    assert_eq!(messages_url(None, "¿Sí?"), "sms:&body=%C2%BFS%C3%AD%3F");
}
