//! Gateway's routes for a bot's own memory: a ranked search of its log and notes, one entry, and its notes. A bot
//! run calls them from its own machine, with the machine's sign-in; Gateway admits only a current run of that bot.
//!
//! Each path is named once here. A note write sends its own idempotency key and, for an edit or a delete, `If-Match`
//! with the revision its caller saw ([`if_match`]), so the client's own `ETag` memory never picks one.

use serde_json::Value;

use crate::url::segment;

/// The header that names a note write, so a resend replays its first answer.
pub const IDEMPOTENCY_KEY: &str = "Idempotency-Key";

/// The answer header that marks a replay of an earlier write's answer.
pub const REPLAYED: &str = "Idempotent-Replayed";

/// The note kinds Gateway accepts. A note without one is a `fact`.
pub const KINDS: [&str; 3] = ["fact", "decision", "procedure"];

/// Whether Gateway serves bot memory, by the account answer (`GET /v1/tenants/me`, or whoami):
/// `features.botMemory` is `true`. Gateway sends it only with bot memory on and its tables ready; left out (off, or a
/// Gateway older than it), no.
pub fn served(account: &Value) -> bool {
    account.pointer("/features/botMemory").and_then(Value::as_bool) == Some(true)
}

/// The bot's memory routes.
fn memory(bot_id: &str) -> String {
    format!("{}/memory", crate::bots::one(bot_id))
}

/// `POST { query, sources?, logSource?, tags?, since?, until?, limit? }`: `{ results }`, best first. A `POST`, so the
/// query stays out of URLs and logs.
pub fn search(bot_id: &str) -> String {
    format!("{}/search", memory(bot_id))
}

/// `GET`: one entry: `line:<seq>` is a log line, any other ID a live note, with its `ETag`. The `:` stays as it is,
/// as RFC 3986 allows in a path segment and as Gateway's route matches it.
pub fn entry(bot_id: &str, entry_id: &str) -> String {
    format!("{}/entries/{}", memory(bot_id), segment(entry_id).replace("%3A", ":"))
}

/// `POST { id, kind?, title, body, tags? }`: 201 with the note at revision 1.
pub fn notes(bot_id: &str) -> String {
    format!("{}/notes", memory(bot_id))
}

/// `PUT { kind?, title, body, tags? }` with `If-Match`: the note at its next revision. `DELETE` with `If-Match`: its
/// tombstone, with no text.
pub fn note(bot_id: &str, note_id: &str) -> String {
    format!("{}/{}", notes(bot_id), segment(note_id))
}

/// The `If-Match` value for a note seen at `revision`: a strong tag, `"3"`.
pub fn if_match(revision: u64) -> String {
    format!("\"{revision}\"")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn paths_encode_each_id() {
        assert_eq!(search("bot_a"), "/v1/bots/bot_a/memory/search");
        assert_eq!(entry("bot_a", "line:42"), "/v1/bots/bot_a/memory/entries/line:42");
        assert_eq!(notes("bot_a"), "/v1/bots/bot_a/memory/notes");
        assert_eq!(note("bot_a", "note/x"), "/v1/bots/bot_a/memory/notes/note%2Fx");
        assert_eq!(if_match(3), "\"3\"");
    }

    #[test]
    fn served_only_when_the_account_says_true() {
        assert!(served(&json!({"features": {"botMemory": true}})));
        assert!(!served(&json!({"features": {"botMemory": false}})));
        assert!(!served(&json!({"features": {"bots": true}})));
        assert!(!served(&json!({})));
    }
}
