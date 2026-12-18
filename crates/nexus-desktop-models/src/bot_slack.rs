//! A Slack trigger's filter, as Gateway matches it. A trigger fires when every field of its filter is in the event,
//! with the same value. A Slack event carries `channel` as Slack's id (`C…` or `G…`), not its name, and `kind`
//! (`message` or `mention`). So a filter must name the channel by its id: a trigger saved with a typed name
//! (`{"channel":"eng-alerts"}`) never fired, and its row says to pick the channel again ([`NAME_NEVER`]).

use nexus_client::connector_reads::SlackChannel;
use serde_json::{Value, json};

/// The line under a Slack trigger saved with a channel's name instead of its id.
pub const NAME_NEVER: &str = "This trigger never runs. Open it and pick the channel again.";

/// Whether `text` is a Slack channel id: `C` or `G`, then uppercase letters and digits.
pub fn is_slack_id(text: &str) -> bool {
    text.len() > 1 && text.starts_with(['C', 'G']) && text.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The filter of a trigger on channel `id`: any message in it, or only the @-mentions of the bot (`mentions`).
pub fn filter(id: &str, mentions: bool) -> Value {
    let mut filter = json!({ "channel": id.trim() });
    if mentions {
        filter["kind"] = json!("mention");
    }
    filter
}

/// A Slack trigger's filter, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// As saved: an id, or a name from before ids.
    pub channel: String,
    /// Only the @-mentions of the bot.
    pub mentions: bool,
}

/// Read a filter that names a channel, and at most the kind of message. None for any other shape.
pub fn read(filter: &Value) -> Option<Watch> {
    let fields = filter.as_object()?;
    if fields.keys().any(|key| !matches!(key.as_str(), "channel" | "kind")) {
        return None;
    }
    let mentions = match fields.get("kind").map(Value::as_str) {
        None | Some(Some("message")) => false,
        Some(Some("mention")) => true,
        Some(_) => return None,
    };
    Some(Watch {
        channel: fields.get("channel")?.as_str()?.to_string(),
        mentions,
    })
}

/// How a row names channel `channel`: `#` and its name when `channels` has it, else the saved value.
pub fn channel_label(channel: &str, channels: &[SlackChannel]) -> String {
    let name = channels
        .iter()
        .find(|known| known.id == channel)
        .map_or(channel, |known| known.name.as_str());
    format!("#{}", name.trim_start_matches('#'))
}

/// A Slack trigger's first line, with its channel as [`channel_label`] gives it.
pub fn title(label: &str, mentions: bool) -> String {
    if mentions {
        format!("An @-mention in {label}")
    } else {
        format!("A message in {label}")
    }
}

#[cfg(test)]
#[path = "bot_slack_tests.rs"]
mod tests;
