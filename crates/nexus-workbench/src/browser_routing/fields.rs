//! No agent types a password, a card number or an ID. Before `browser_type` fills a field, the page script describes
//! it (`window.__nxPreview.describe`), and [`classify`] says whether the field is one of these. Each browser that
//! answers `nexus_browser` refuses such a field: the app's hands the tab to the person, and a cloud machine's says the
//! person fills it.

use serde_json::Value;

/// What a field asks for, when no agent may type it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Password,
    Card,
    Id,
}

/// `autocomplete` tokens that name a secret (the HTML autofill field names).
const PASSWORD_AUTOFILL: &[&str] = &["current-password", "new-password"];
const CARD_AUTOFILL: &[&str] = &["cc-number", "cc-csc", "cc-exp", "cc-exp-month", "cc-exp-year"];

/// Word runs in a field's name, id, label or placeholder that name a secret. A run matches consecutive words.
const PASSWORD_WORDS: &[&[&str]] = &[&["password"], &["passwd"], &["passcode"], &["passphrase"]];
const CARD_WORDS: &[&[&str]] = &[
    &["card", "number"],
    &["cardnumber"],
    &["cc", "number"],
    &["cc", "num"],
    &["ccnumber"],
    &["credit", "card"],
    &["debit", "card"],
    &["cvc"],
    &["cvv"],
    &["cvc2"],
    &["cvv2"],
    &["csc"],
    &["card", "verification"],
    &["card", "security", "code"],
];
const ID_WORDS: &[&[&str]] = &[
    &["ssn"],
    &["social", "security"],
    &["passport"],
    &["national", "id"],
    &["national", "identity"],
    &["national", "insurance"],
    &["identity", "card"],
    &["identity", "number"],
    &["id", "card"],
    &["tax", "id"],
    &["taxpayer", "id"],
    &["driver", "license"],
    &["drivers", "license"],
    &["driver", "licence"],
    &["drivers", "licence"],
    &["driving", "licence"],
    &["driving", "license"],
];

/// Whether the field `describe` gave is a password, card or ID field, and which. `None` for any other field.
pub fn classify(field: &Value) -> Option<Kind> {
    let text = |key: &str| field[key].as_str().unwrap_or_default().to_ascii_lowercase();
    if text("type") == "password" {
        return Some(Kind::Password);
    }
    let autocomplete = text("autocomplete");
    let tokens: Vec<&str> = autocomplete.split_whitespace().collect();
    if tokens.iter().any(|token| PASSWORD_AUTOFILL.contains(token)) {
        return Some(Kind::Password);
    }
    if tokens.iter().any(|token| CARD_AUTOFILL.contains(token)) {
        return Some(Kind::Card);
    }
    let words: Vec<String> = ["name", "id", "label", "placeholder"]
        .iter()
        .flat_map(|key| words(field[*key].as_str().unwrap_or_default()))
        .collect();
    [
        (Kind::Password, PASSWORD_WORDS),
        (Kind::Card, CARD_WORDS),
        (Kind::Id, ID_WORDS),
    ]
    .into_iter()
    .find(|(_, runs)| runs.iter().any(|run| has_run(&words, run)))
    .map(|(kind, _)| kind)
}

/// The lowercase words of `text`, split at anything not a letter or digit and where a lower letter meets an upper one
/// (`cardNumber`, `card_number` and `card-number` all give `card`, `number`). `ID` stays one word.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for char in text.chars() {
        // "Driver's" is one word, "drivers".
        if matches!(char, '\'' | '\u{2019}') {
            continue;
        }
        if !char.is_ascii_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous_lower = false;
            continue;
        }
        if char.is_ascii_uppercase() && previous_lower && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = char.is_ascii_lowercase() || char.is_ascii_digit();
        word.push(char.to_ascii_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn has_run(words: &[String], run: &[&str]) -> bool {
    words
        .windows(run.len())
        .any(|window| window.iter().zip(run).all(|(word, want)| word == want))
}

impl Kind {
    /// What the field asks for, in a sentence.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Password => "a password",
            Kind::Card => "a card number",
            Kind::Id => "an ID number",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn password_fields_are_found_by_type_autofill_or_name() {
        assert_eq!(classify(&json!({"type":"password"})), Some(Kind::Password));
        assert_eq!(classify(&json!({"type":"PASSWORD"})), Some(Kind::Password));
        assert_eq!(
            classify(&json!({"type":"text","autocomplete":"section-a current-password"})),
            Some(Kind::Password)
        );
        // A "show password" toggle turns the input to text: its name still says it.
        assert_eq!(
            classify(&json!({"type":"text","name":"user_password"})),
            Some(Kind::Password)
        );
        assert_eq!(
            classify(&json!({"type":"text","label":"Passcode"})),
            Some(Kind::Password)
        );
    }

    #[test]
    fn card_fields_are_found_by_autofill_or_name() {
        assert_eq!(classify(&json!({"autocomplete":"cc-number"})), Some(Kind::Card));
        assert_eq!(classify(&json!({"autocomplete":"billing cc-csc"})), Some(Kind::Card));
        assert_eq!(classify(&json!({"id":"cardNumber"})), Some(Kind::Card));
        assert_eq!(classify(&json!({"name":"card-number"})), Some(Kind::Card));
        assert_eq!(classify(&json!({"placeholder":"CVV"})), Some(Kind::Card));
        assert_eq!(classify(&json!({"label":"Credit card"})), Some(Kind::Card));
    }

    #[test]
    fn id_fields_are_found_by_name() {
        assert_eq!(classify(&json!({"label":"Social Security number"})), Some(Kind::Id));
        assert_eq!(classify(&json!({"name":"ssn"})), Some(Kind::Id));
        assert_eq!(classify(&json!({"id":"passportNumber"})), Some(Kind::Id));
        assert_eq!(classify(&json!({"label":"Driver's license"})), Some(Kind::Id));
        assert_eq!(classify(&json!({"label":"Tax ID"})), Some(Kind::Id));
    }

    #[test]
    fn ordinary_fields_are_typed() {
        for field in [
            json!({"type":"text","name":"q","label":"Search"}),
            json!({"type":"email","autocomplete":"username","label":"Email"}),
            json!({"type":"text","id":"user-id","label":"User ID"}),
            json!({"type":"text","name":"className"}),
            json!({"type":"text","name":"postcode","autocomplete":"postal-code"}),
            json!({"type":"text","label":"Order number"}),
            json!({}),
        ] {
            assert_eq!(classify(&field), None, "{field}");
        }
    }

    #[test]
    fn words_split_at_case_and_separators() {
        assert_eq!(words("cardNumber"), ["card", "number"]);
        assert_eq!(words("card_number-2"), ["card", "number", "2"]);
        assert_eq!(words("Tax ID"), ["tax", "id"]);
        assert_eq!(words("SSN"), ["ssn"]);
        assert_eq!(Kind::Card.noun(), "a card number");
    }
}
