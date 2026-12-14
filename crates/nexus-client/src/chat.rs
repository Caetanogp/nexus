//! Gateway's chat routes: the person's chats, one chat's messages, attachments, rewind and suggestion, the voice
//! token, the voice's speech and the one-shot completion.
//!
//! Each path is named once here. The caller sends the call with its own transport. An id is encoded with [`enc`], as
//! the gateway worker always did, except [`session_form`], which keeps the form encoding the chat menu and the share
//! dialog always used (a space is `+`).

use crate::url::{enc, form};

/// `GET`: the person's chats. `POST`: start one.
pub const SESSIONS: &str = "/v1/chat/sessions";
/// `GET`: the first 50 chats the sidebar lists, without the archived ones.
pub const RECENT: &str = "/v1/chat/sessions?limit=50&archived=exclude";
/// `GET`: the first 50 archived chats.
pub const ARCHIVED: &str = "/v1/chat/sessions?limit=50&archived=only";
/// `POST`: a short-lived token for the speech socket of dictation and voice mode.
pub const VOICE_SOCKET: &str = "/v1/chat/voice-token";
/// `POST`: one piece of a voice-mode answer, up to [`VOICE_SPEECH_MAX_CHARS`] characters, said as `audio/mpeg`.
pub const VOICE_SPEECH: &str = "/v1/chat/voice-speech";
/// The longest text one [`VOICE_SPEECH`] says.
pub const VOICE_SPEECH_MAX_CHARS: usize = 500;
/// `POST`: one answer to one prompt, without a chat.
pub const COMPLETIONS: &str = "/v1/chat/completions";

/// `GET`: one chat. `PATCH`: change it. `DELETE`: remove it.
pub fn session(id: &str) -> String {
    format!("{SESSIONS}/{}", enc(id))
}

/// [`session`], with the id form-encoded.
pub fn session_form(id: &str) -> String {
    format!("{SESSIONS}/{}", form(id))
}

/// `POST`: send a message to one chat. Gateway answers with a stream of events.
pub fn messages(id: &str) -> String {
    format!("{SESSIONS}/{}/messages", enc(id))
}

/// `GET`: one attachment of one chat.
pub fn attachment(session: &str, attachment: &str) -> String {
    format!("{SESSIONS}/{}/attachments/{}", enc(session), enc(attachment))
}

/// `POST`: go back to one message of one chat (`messageId`).
pub fn rewind(session: &str) -> String {
    format!("{SESSIONS}/{}/rewind", enc(session))
}

/// `POST`: a suggested next prompt for one chat.
pub fn suggest(session: &str) -> String {
    format!("{SESSIONS}/{}/suggest", enc(session))
}

/// Whether `path` is a chat route of any kind.
pub fn is_chat(path: &str) -> bool {
    path.starts_with("/v1/chat/")
}

/// Whether `path` is one chat or something under it.
pub fn is_in_session(path: &str) -> bool {
    path.starts_with("/v1/chat/sessions/")
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
