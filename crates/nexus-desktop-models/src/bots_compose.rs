//! What a bot's message box can do now. The bot page draws it ([`composing`]); Gateway has the last word.

use nexus_client::bot_sessions::RunCard;
use nexus_client::bots::{Bot, BotPauseReason};

use super::{Chat, WriteState};

/// The message box's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Composing {
    /// A message can go now.
    pub ready: bool,
    /// A run is queued or at work: the message starts one more, so the button says Queue.
    pub queues: bool,
    /// Why no message can go, when the person can know or change it.
    pub blocked: Option<&'static str>,
}

/// The message box of `bot` over `chat` (None until it is read), while its last send is `sending`.
pub fn composing(bot: &Bot, chat: Option<&Chat>, sending: &WriteState) -> Composing {
    let blocked = refuses(bot);
    Composing {
        ready: chat.is_some() && *sending != WriteState::Sending && blocked.is_none(),
        queues: chat.is_some_and(Chat::live),
        blocked,
    }
}

/// Why Gateway refuses a message to `bot`: a paused bot takes none, except while a quota pause runs.
fn refuses(bot: &Bot) -> Option<&'static str> {
    if !bot.paused || bot.paused_reason == Some(BotPauseReason::Quota) {
        return None;
    }
    Some(if bot.paused_reason.is_some_and(BotPauseReason::by_hand) {
        "The bot is paused. Resume it to send a message."
    } else {
        "The bot is paused. It takes messages again once the pause ends."
    })
}

/// What the person sent in the chat, oldest first, each text once in its newest place: Up and Down walk through it.
pub fn sent(cards: &[RunCard]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Cards come newest first.
    for text in cards.iter().filter_map(|card| card.message.as_deref()) {
        let text = text.trim();
        if !text.is_empty() && !out.iter().any(|seen| seen == text) {
            out.push(text.to_string());
        }
    }
    out.reverse();
    out
}

#[cfg(test)]
#[path = "bots_compose_tests.rs"]
mod tests;
