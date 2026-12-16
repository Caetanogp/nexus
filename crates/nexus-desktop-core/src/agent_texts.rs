//! Text a contact from the Mac: the answer's text cards, read strictly as the kit's `answerTexts`, and the card's logic
//! as the phone's `contact-text.ts` has it. The agent prepares a text to a person the asker names, or an invitation to
//! Nexus. The app finds the person in this Mac's contacts, which never leave it, shows the recipient and the exact
//! text for approval, and opens Messages with both filled in. Nothing is sent until the person sends it there.
//!
//! Only the Mac build asks for text cards (`texts: true` on its asks, [`TEXTS`]): elsewhere no card ever arrives.

use serde_json::Value;

use crate::agent::Message;

/// Whether this build can text from the device: the Mac, through Contacts and Messages.
pub const TEXTS: bool = cfg!(target_os = "macos");

/// The most text cards one answer shows.
pub const MAX_TEXTS: usize = 3;
/// A card's longest recipient name.
pub const TEXT_TO_CHARS: usize = 80;
/// A card's longest text.
pub const TEXT_CHARS: usize = 1_000;
/// The most contacts a card lists to choose from.
pub const MAX_MATCHES: usize = 5;

/// A text the agent prepared: who it is for, as the person said it, the exact text, and whether it invites to Nexus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentText {
    pub to: String,
    pub text: String,
    pub invite: bool,
}

/// An answer's text cards: a recipient name on one line and a text, each within its bound, with no control character
/// but a line break in the text. An entry that is not one is left out, and each recipient and text shows once.
pub fn answer_texts(message: &Message) -> Vec<AgentText> {
    let Message::Answer { texts, .. } = message else {
        return Vec::new();
    };
    let Some(items) = texts.as_array() else {
        return Vec::new();
    };
    let mut found: Vec<AgentText> = Vec::new();
    for entry in items {
        let Some(text) = entry.get("text").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(to) = one_line(entry.get("to"), TEXT_TO_CHARS) else {
            continue;
        };
        if text.is_empty() || text.chars().count() > TEXT_CHARS || text.chars().any(|c| c.is_control() && c != '\n') {
            continue;
        }
        if found
            .iter()
            .any(|seen| seen.to.to_lowercase() == to.to_lowercase() && seen.text == text)
        {
            continue;
        }
        let invite = entry.get("invite").and_then(Value::as_bool) == Some(true);
        found.push(AgentText {
            to,
            text: text.to_string(),
            invite,
        });
        if found.len() == MAX_TEXTS {
            break;
        }
    }
    found
}

/// A string on one line, cut to `limit` characters; None when nothing is left.
fn one_line(value: Option<&Value>, limit: usize) -> Option<String> {
    let text = value?.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = text.chars().take(limit).collect();
    let cut = cut.trim();
    (!cut.is_empty()).then(|| cut.to_string())
}

/// A contact as this Mac's Contacts gives it: the name fields and the phones it holds, each with its raw label.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceContact {
    pub id: String,
    pub given_name: String,
    pub family_name: String,
    pub nickname: String,
    pub phones: Vec<(String, String)>,
}

/// One phone number to text, with its label as people read it ("mobile", "work").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneChoice {
    pub label: String,
    pub number: String,
}

/// A contact that matches, with the numbers it can be texted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactMatch {
    pub id: String,
    pub name: String,
    pub phones: Vec<PhoneChoice>,
}

/// A name folded for comparing: lower case, no accents, single spaces.
pub fn folded(name: &str) -> String {
    name.chars()
        .map(unaccented)
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A Latin letter without its accent, as NFD then dropping the marks gives it for the letters names use.
fn unaccented(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'Ā' => 'A',
        'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
        'É' | 'È' | 'Ê' | 'Ë' | 'Ē' => 'E',
        'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
        'Í' | 'Ì' | 'Î' | 'Ï' | 'Ī' => 'I',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ō' => 'o',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ō' => 'O',
        'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
        'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ū' => 'U',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ç' => 'c',
        'Ç' => 'C',
        'ý' | 'ÿ' => 'y',
        'Ý' => 'Y',
        _ => c,
    }
}

/// macOS keeps its built-in labels as `_$!<Mobile>!$_`; people read `mobile`.
pub fn phone_label(label: &str) -> String {
    let bare = label.trim();
    let bare = bare.strip_prefix("_$!<").unwrap_or(bare);
    let bare = bare.strip_suffix(">!$_").unwrap_or(bare).trim();
    if bare.is_empty() {
        "phone".into()
    } else {
        bare.to_lowercase()
    }
}

/// A contact's name as people read it: the given and family names, else the nickname.
pub fn contact_name(contact: &DeviceContact) -> String {
    let full = [contact.given_name.trim(), contact.family_name.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if full.is_empty() {
        contact.nickname.trim().to_string()
    } else {
        full
    }
}

/// A contact's numbers, each once (by its digits), in the order Contacts keeps them.
pub fn phone_choices(contact: &DeviceContact) -> Vec<PhoneChoice> {
    let mut choices: Vec<PhoneChoice> = Vec::new();
    for (label, number) in &contact.phones {
        let number = number.trim();
        let digits = digits(number);
        if digits.is_empty() || choices.iter().any(|seen| self::digits(&seen.number) == digits) {
            continue;
        }
        choices.push(PhoneChoice {
            label: phone_label(label),
            number: number.to_string(),
        });
    }
    choices
}

fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

/// How well a name fits `to`: 3 for the whole name, 2 for the first name, 1 when every word of `to` starts a word of
/// the name, 0 for no match.
pub fn name_score(name: &str, to: &str) -> u8 {
    let have = folded(name);
    let want = folded(to);
    if have.is_empty() || want.is_empty() {
        return 0;
    }
    if have == want {
        return 3;
    }
    let words: Vec<&str> = have.split(' ').collect();
    if words[0] == want {
        return 2;
    }
    let all = want
        .split(' ')
        .all(|part| words.iter().any(|word| word.starts_with(part)));
    u8::from(all)
}

/// The contacts that match `to`, best first: each with a name and at least one number, at most [`MAX_MATCHES`]. A tie
/// keeps Contacts' order. A nickname counts as a second name for the same contact.
pub fn contact_matches(contacts: &[DeviceContact], to: &str) -> Vec<ContactMatch> {
    let mut rows: Vec<(u8, usize, ContactMatch)> = contacts
        .iter()
        .enumerate()
        .filter_map(|(at, contact)| {
            let name = contact_name(contact);
            let score = name_score(&name, to).max(name_score(&contact.nickname, to));
            let phones = phone_choices(contact);
            (score > 0 && !phones.is_empty() && !name.is_empty()).then(|| {
                let found = ContactMatch {
                    id: contact.id.clone(),
                    name,
                    phones,
                };
                (score, at, found)
            })
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    rows.into_iter().take(MAX_MATCHES).map(|(_, _, found)| found).collect()
}

/// The text the person sends: the card's own, and for an invitation their referral link after it, once.
/// `link_missing`: an invitation with no link to add (the program is paused, or every invitation is used), so the card
/// says so.
pub fn text_to_send(card: &AgentText, link: Option<&str>) -> (String, bool) {
    if !card.invite {
        return (card.text.clone(), false);
    }
    match link.filter(|link| !link.is_empty()) {
        None => (card.text.clone(), true),
        Some(link) if card.text.contains(link) => (card.text.clone(), false),
        Some(link) => (format!("{}\n\n{link}", card.text), false),
    }
}

/// The card's first line: what it prepares, with the verb first.
pub fn text_card_title(card: &AgentText) -> String {
    if card.invite {
        format!("Invite {} to Nexus", card.to)
    } else {
        format!("Text {}", card.to)
    }
}

/// The `sms:` link that opens Messages on the Mac with `number` as the recipient and `text` in the box. The number keeps
/// only its digits and a leading `+`. With no number, Messages opens a new message and the person picks who gets it.
pub fn messages_url(number: Option<&str>, text: &str) -> String {
    let to = number
        .map(|number| {
            let plus = number.trim_start().starts_with('+');
            format!("{}{}", if plus { "+" } else { "" }, digits(number))
        })
        .unwrap_or_default();
    format!("sms:{to}&body={}", encode(text))
}

/// Percent-encoding for a URL's query value: every byte but the unreserved ones.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
#[path = "agent_texts_tests.rs"]
mod tests;
