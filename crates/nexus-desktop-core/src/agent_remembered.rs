//! "Remembered", with Undo: the notes Nexus kept from the conversation, read strictly as the kit's TypeScript reader
//! reads them, and the words of the quiet row under them, as the phone writes them. Nexus GPUI draws the row
//! (`apps/desktop/src/pages/agent/remembered.rs`). Undo is `DELETE /agent/memory/notes/{id}`.
//!
//! Two messages carry notes. An answer's `remembered` lists the notes Nexus learned since its last answer. The reply
//! to "Remember that …" is a notice (`topic: "memory"`, `state: "remembered"`) whose `note` is the one it kept.
//! Older servers send neither, and the thread then shows the notice's own text.

use serde_json::Value;

use crate::agent::{Message, note_id};

/// The most remembered rows one message shows.
pub const MAX_REMEMBERED: usize = 3;

/// One note Nexus kept: its id, which Undo forgets, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembered {
    pub id: String,
    pub text: String,
}

/// The notes a message carries: an answer's `remembered`, or a remembered notice's `note`. An entry without a note
/// id the agent API could have written, or without text, is left out. Each id shows once, and at most
/// [`MAX_REMEMBERED`] show. Any other message carries none.
pub fn remembered_notes(message: &Message) -> Vec<Remembered> {
    let entries: Vec<&Value> = match message {
        Message::Answer { remembered, .. } => remembered.as_array().map(|items| items.iter().collect()),
        Message::Notice { topic, state, note, .. } if topic == "memory" && state == "remembered" => Some(vec![note]),
        _ => None,
    }
    .unwrap_or_default();
    let mut found: Vec<Remembered> = Vec::new();
    for entry in entries {
        let Some(note) = note_of(entry) else { continue };
        if found.iter().any(|seen| seen.id == note.id) {
            continue;
        }
        found.push(note);
        if found.len() == MAX_REMEMBERED {
            break;
        }
    }
    found
}

fn note_of(entry: &Value) -> Option<Remembered> {
    let id = entry.get("id")?.as_str().filter(|id| note_id(id))?;
    let text = entry.get("text")?.as_str()?.trim();
    (!text.is_empty()).then(|| Remembered {
        id: id.to_string(),
        text: text.to_string(),
    })
}

/// Where a remembered note's Undo stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Undo {
    /// Kept: the row offers Undo.
    #[default]
    Kept,
    /// The forget call is in flight.
    Forgetting,
    Forgotten,
    /// The forget call failed: the row offers Try again.
    Failed,
}

/// What Undo's `DELETE` answered: any success is forgotten, whatever count it says (none included); an error failed.
pub fn undone(status: u16) -> Undo {
    if (200..300).contains(&status) {
        Undo::Forgotten
    } else {
        Undo::Failed
    }
}

/// The row's words, and its action when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub action: Option<&'static str>,
}

pub const UNDO: &str = "Undo";
pub const TRY_AGAIN: &str = "Try again";

/// The row for a note as its Undo stands.
pub fn remembered_row(text: &str, undo: Undo) -> Row {
    let kept = format!("Remembered: {text}");
    match undo {
        Undo::Kept => Row {
            text: kept,
            action: Some(UNDO),
        },
        Undo::Forgetting => Row {
            text: kept,
            action: None,
        },
        Undo::Forgotten => Row {
            text: "Forgotten.".into(),
            action: None,
        },
        Undo::Failed => Row {
            text: format!("{kept}. Undo did not go through."),
            action: Some(TRY_AGAIN),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(value: Value) -> Message {
        serde_json::from_value(value).expect("a message")
    }

    fn ids(found: &[Remembered]) -> Vec<&str> {
        found.iter().map(|note| note.id.as_str()).collect()
    }

    #[test]
    fn an_answer_lists_its_remembered_notes_strictly() {
        let answer = message(json!({ "kind": "answer", "text": "Sure.", "remembered": [
            { "id": "n1", "text": "  Ana is my sister " },
            { "id": "n1", "text": "Again" },
            { "id": "../x", "text": "Bad id" },
            { "id": "has space", "text": "Bad id" },
            { "id": "x".repeat(129), "text": "Too long" },
            { "id": "n2", "text": "   " },
            { "id": "n3" },
            { "id": 7, "text": "Number id" },
            "n4",
            { "id": "a.b_c:d-E9", "text": "Odd but fine" },
            { "id": "n5", "text": "Third" },
            { "id": "n6", "text": "Fourth" },
        ]}));
        let found = remembered_notes(&answer);
        assert_eq!(
            ids(&found),
            vec!["n1", "a.b_c:d-E9", "n5"],
            "at most three, each id once"
        );
        assert_eq!(found[0].text, "Ana is my sister");

        for odd in [json!(null), json!({}), json!("n1"), json!([])] {
            let answer = message(json!({ "kind": "answer", "text": "x", "remembered": odd }));
            assert!(remembered_notes(&answer).is_empty());
        }
        assert!(remembered_notes(&message(json!({ "kind": "answer", "text": "x" }))).is_empty());
    }

    #[test]
    fn a_remembered_notice_carries_its_note() {
        let notice = |topic: &str, state: &str, note: Value| {
            message(
                json!({ "kind": "notice", "text": "Remembered. Ana is my sister", "topic": topic,
                "state": state, "note": note }),
            )
        };
        let note = json!({ "id": "8c1f0e2a-6a1b-4c9e-9a51-0e8c6b1a2d3f", "text": "Ana is my sister" });
        assert_eq!(
            remembered_notes(&notice("memory", "remembered", note.clone())),
            vec![Remembered {
                id: "8c1f0e2a-6a1b-4c9e-9a51-0e8c6b1a2d3f".into(),
                text: "Ana is my sister".into()
            }]
        );
        assert!(remembered_notes(&notice("memory", "forgotten", note.clone())).is_empty());
        assert!(remembered_notes(&notice("watches", "remembered", note)).is_empty());
        assert!(remembered_notes(&notice("memory", "remembered", json!({ "id": "", "text": "x" }))).is_empty());
        // An older server leaves the note out: the notice keeps its own text.
        let older =
            message(json!({ "kind": "notice", "text": "Remembered.", "topic": "memory", "state": "remembered" }));
        assert!(remembered_notes(&older).is_empty());
        assert!(remembered_notes(&message(json!({ "kind": "forgotten", "count": 1 }))).is_empty());
    }

    #[test]
    fn the_row_says_where_undo_stands() {
        let row = |undo| remembered_row("Ana is my sister", undo);
        assert_eq!(
            row(Undo::Kept),
            Row {
                text: "Remembered: Ana is my sister".into(),
                action: Some("Undo")
            }
        );
        assert_eq!(
            row(Undo::Forgetting),
            Row {
                text: "Remembered: Ana is my sister".into(),
                action: None
            }
        );
        assert_eq!(
            row(Undo::Forgotten),
            Row {
                text: "Forgotten.".into(),
                action: None
            }
        );
        assert_eq!(
            row(Undo::Failed),
            Row {
                text: "Remembered: Ana is my sister. Undo did not go through.".into(),
                action: Some("Try again")
            }
        );
    }

    #[test]
    fn any_success_forgets_and_an_error_fails() {
        for status in [200, 204, 299] {
            assert_eq!(undone(status), Undo::Forgotten);
        }
        for status in [0, 401, 404, 500, 502] {
            assert_eq!(undone(status), Undo::Failed);
        }
    }
}
