//! No agent types a password, a card number or an ID. Before `browser_type` fills a field, the page script describes
//! it (`window.__nxPreview.describe`), and [`classify`] says whether the field is one of these. Such a field is refused:
//! the browser hands the tab to the person ([`HandOver`]), who fills it from their password manager (the Keychain on a
//! Mac) or on the provider's own page, then gives the browser back. A sign-in the browser already holds stays reusable:
//! its cookies live in the session's profile, and the agent never needs the password itself.

use serde_json::Value;

/// What a field asks for, when no agent may type it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Password,
    Card,
    Id,
}

/// A hand-over on screen: what the field asks for, on which tab and site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HandOver {
    pub kind: Kind,
    pub tab: String,
    pub host: String,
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
pub(crate) fn classify(field: &Value) -> Option<Kind> {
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
    fn noun(self) -> &'static str {
        match self {
            Kind::Password => "a password",
            Kind::Card => "a card number",
            Kind::Id => "an ID number",
        }
    }
}

impl HandOver {
    /// The pane's line: what the person fills, and how.
    pub(crate) fn notice(&self, agent: &str) -> String {
        format!(
            "{} needs {} on {}. Agents never type it: fill it yourself from your password manager, then give the \
             browser back.",
            agent,
            self.kind.noun(),
            self.host
        )
    }
}

/// What the agent hears: the field is refused, the person has the browser, and how to go on.
pub(crate) fn refusal(kind: Kind) -> String {
    format!(
        "This field asks for {}. No agent types a password, card number or ID. The browser is handed to the person, \
         who fills it from their password manager or on the provider's own page. Do not ask for the value in the chat. \
         Wait, then continue with browser_read once they give the browser back.",
        kind.noun()
    )
}

/// The notification's text.
pub(crate) const NOTICE: &str = "Fill in a sign-in or payment field yourself to continue your website task.";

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
    }

    #[test]
    fn the_agent_hears_why_and_the_person_hears_how() {
        let text = refusal(Kind::Card);
        assert!(text.contains("a card number") && text.contains("browser_read"));
        let shown = HandOver {
            kind: Kind::Password,
            tab: "t1".into(),
            host: "example.com".into(),
        };
        assert_eq!(
            shown.notice("Claude Code"),
            "Claude Code needs a password on example.com. Agents never type it: fill it yourself from your password \
             manager, then give the browser back."
        );
        assert!(refusal(Kind::Password).contains("once they give the browser back"));
    }
}
