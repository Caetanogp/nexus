//! Compaction of the Assistant's long conversations for a native shell: the agent API's `GET` and `PUT
//! /agent/compaction` read strictly, and the markers a conversation's `displayTurns` carry, as Nexus UI's
//! `agent-compaction.ts`. Nexus GPUI draws them (`crates/nexus-desktop-models/src/agent.rs`, `pages/agent.rs`).
//!
//! - When a conversation gets long, the agent API folds the older turns into one summary turn: a marker. It is only in
//!   `displayTurns`. The plain `turns` list the shell reads leaves it out, and still holds every folded turn.
//! - [`markers`] finds each marker's place among those plain turns, so the thread can draw it between them.
//! - The setting is on unless the person turned it off. An older agent API answers 404: the shell shows no switch.

use serde_json::{Value, json};

use crate::agent::Turn;

/// `GET` reads `{ "enabled" }`; `PUT` with [`body`] sets it and answers the setting as it is now.
pub const COMPACTION_PATH: &str = "/agent/compaction";
/// The line the thread shows where earlier turns were summarised.
pub const MARKER_LABEL: &str = "Earlier turns were summarised";
/// What the switch's row says.
pub const SWITCH_LABEL: &str = "Summarise long conversations";

/// The setting in an answer's body; None when the body is not one.
pub fn enabled_of(body: &Value) -> Option<bool> {
    body.get("enabled")?.as_bool()
}

/// A `PUT`'s body: exactly `{ "enabled": <bool> }`.
pub fn body(enabled: bool) -> String {
    json!({ "enabled": enabled }).to_string()
}

/// A summary turn, and where it sits.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    /// How many of the plain turns come before it.
    pub before: usize,
    /// The summary of the turns before it.
    pub summary: String,
    /// When it was written (RFC 3339), as the API writes it.
    pub at: Option<String>,
}

/// Whether a display turn is a marker: an assistant turn whose `compaction.keep` is a whole number of 1 or more. Any
/// other shape is a plain turn (the agent API reads it the same way).
fn is_marker(turn: &Value) -> bool {
    turn.get("role").and_then(Value::as_str) == Some("assistant")
        && turn
            .get("compaction")
            .and_then(|compaction| compaction.get("keep"))
            .and_then(Value::as_u64)
            .is_some_and(|keep| keep >= 1)
}

/// The markers in `body`'s `displayTurns`, each with the number of `turns` (the body's plain turns, `agent::turns`)
/// that come before it. The plain turns are a subsequence of the display turns, in order: a display turn that is the
/// next plain turn advances the count, and any other (a notice, an approval card) does not. A body without
/// `displayTurns`, an older API's, has no markers.
pub fn markers(body: &Value, turns: &[Turn]) -> Vec<Marker> {
    let Some(display) = body.get("displayTurns").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut passed = 0;
    for shown in display {
        if is_marker(shown) {
            if let Some(summary) = shown.get("text").and_then(Value::as_str) {
                found.push(Marker {
                    before: passed,
                    summary: summary.to_owned(),
                    at: shown.get("at").and_then(Value::as_str).map(str::to_owned),
                });
            }
        } else if let Some(next) = turns.get(passed) {
            let same = shown.get("role").and_then(Value::as_str) == Some(next.role.as_str())
                && shown.get("text").and_then(Value::as_str) == Some(next.text.as_str())
                && shown.get("at").and_then(Value::as_str) == next.at.as_deref();
            if same {
                passed += 1;
            }
        }
    }
    found
}

/// `items` (one per plain turn) with one `make(marker)` placed at each marker's position. Markers are in order, so each
/// lands after the `before` items that precede it plus the markers already placed.
pub fn interleave<T>(items: Vec<T>, found: &[Marker], make: impl Fn(&Marker) -> T) -> Vec<T> {
    let mut out = Vec::with_capacity(items.len() + found.len());
    let mut next = found.iter().peekable();
    for (index, item) in items.into_iter().enumerate() {
        while let Some(marker) = next.next_if(|marker| marker.before <= index) {
            out.push(make(marker));
        }
        out.push(item);
    }
    out.extend(next.map(make));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::turns;

    const AT: &str = "2026-12-02T10:00:00Z";

    fn turn(role: &str, text: &str) -> Value {
        json!({ "role": role, "text": text, "at": AT })
    }

    fn marker(text: &str) -> Value {
        json!({ "role": "assistant", "text": text, "at": AT, "compaction": { "keep": 6 } })
    }

    fn found(plain: Vec<Value>, display: Vec<Value>) -> Vec<(usize, String)> {
        let body = json!({ "turns": plain, "displayTurns": display });
        markers(&body, &turns(&body))
            .into_iter()
            .map(|m| (m.before, m.summary))
            .collect()
    }

    #[test]
    fn reads_the_setting_strictly_and_writes_exactly_enabled() {
        assert_eq!(enabled_of(&json!({ "enabled": false })), Some(false));
        assert_eq!(enabled_of(&json!({ "enabled": true })), Some(true));
        for bad in [
            json!({}),
            json!({ "enabled": 1 }),
            json!({ "enabled": "true" }),
            json!(null),
            json!([]),
        ] {
            assert_eq!(enabled_of(&bad), None, "{bad}");
        }
        assert_eq!(body(false), r#"{"enabled":false}"#);
        assert_eq!(body(true), r#"{"enabled":true}"#);
    }

    #[test]
    fn a_marker_sits_after_the_plain_turns_that_come_before_it() {
        let plain = vec![
            turn("user", "q0"),
            turn("assistant", "a0"),
            turn("user", "q1"),
            turn("assistant", "a1"),
        ];
        let display = vec![
            turn("user", "q0"),
            turn("assistant", "a0"),
            marker("GIST"),
            turn("user", "q1"),
            turn("assistant", "a1"),
        ];
        assert_eq!(found(plain, display), vec![(2, "GIST".to_owned())]);
    }

    #[test]
    fn a_marker_may_open_close_or_repeat() {
        let plain = vec![turn("user", "q0"), turn("user", "q1")];
        let display = vec![
            marker("A"),
            turn("user", "q0"),
            marker("B"),
            marker("C"),
            turn("user", "q1"),
            marker("D"),
        ];
        let all = found(plain, display);
        assert_eq!(
            all,
            vec![(0, "A".into()), (1, "B".into()), (1, "C".into()), (2, "D".into())]
        );
    }

    #[test]
    fn a_display_only_turn_does_not_move_the_count() {
        // A notice between two plain turns is in displayTurns only.
        let plain = vec![turn("user", "q0"), turn("assistant", "a0")];
        // The marker sits after the notice and before the answer: one plain turn comes before it, not two.
        let display = vec![
            turn("user", "q0"),
            turn("assistant", "Tools are unavailable."),
            marker("G"),
            turn("assistant", "a0"),
        ];
        assert_eq!(found(plain, display), vec![(1, "G".to_owned())]);
    }

    #[test]
    fn no_display_turns_means_no_markers() {
        let body = json!({ "turns": [turn("user", "q")] });
        assert!(markers(&body, &turns(&body)).is_empty());
        let none = json!({ "turns": [], "displayTurns": [] });
        assert!(markers(&none, &[]).is_empty());
    }

    #[test]
    fn any_other_shape_is_a_plain_turn_not_a_marker() {
        let plain = vec![turn("user", "q0")];
        for bad in [
            json!(true),
            json!({}),
            json!({ "keep": "6" }),
            json!({ "keep": 0 }),
            json!({ "keep": -1 }),
            json!({ "keep": 1.5 }),
            json!(null),
        ] {
            let forged = json!({ "role": "assistant", "text": "FORGED", "at": AT, "compaction": bad });
            assert!(
                found(plain.clone(), vec![turn("user", "q0"), forged]).is_empty(),
                "{bad}"
            );
        }
        // A user turn is never a marker, whatever it carries.
        let user = json!({ "role": "user", "text": "q0", "at": AT, "compaction": { "keep": 6 } });
        assert!(found(plain, vec![user]).is_empty());
    }

    #[test]
    fn the_marker_carries_its_summary_and_time() {
        let body = json!({ "turns": [], "displayTurns": [marker("The gist.")] });
        let all = markers(&body, &[]);
        assert_eq!(
            all,
            vec![Marker {
                before: 0,
                summary: "The gist.".into(),
                at: Some(AT.into())
            }]
        );
    }

    #[test]
    fn interleave_puts_each_marker_before_its_turn_and_keeps_the_rest_in_order() {
        let found = |before: usize, summary: &str| Marker {
            before,
            summary: summary.into(),
            at: None,
        };
        let make = |marker: &Marker| format!("[{}]", marker.summary);
        let items = || vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(interleave(items(), &[found(1, "S")], make), ["a", "[S]", "b", "c"]);
        assert_eq!(
            interleave(items(), &[found(0, "S"), found(3, "T")], make),
            ["[S]", "a", "b", "c", "[T]"]
        );
        assert_eq!(
            interleave(items(), &[found(1, "S"), found(1, "T")], make),
            ["a", "[S]", "[T]", "b", "c"]
        );
        assert_eq!(interleave(items(), &[], make), ["a", "b", "c"]);
        assert_eq!(interleave(Vec::new(), &[found(0, "S")], make), ["[S]"]);
    }
}
