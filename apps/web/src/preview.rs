//! The preview's sample chats: what the app shows on a host without nexus.inc's sign-in, so its drawing can be
//! checked anywhere. Nothing here reaches Gateway.

use crate::gateway::{ChatSummary, Message};

/// The preview's written answer, streamed a word at a time.
pub const ANSWER: &str = "This is a preview without a Nexus sign-in, so this answer is written by the page itself. \
Open nexus.inc/app/gpui while signed in to chat with Nexus for real. Everything you see here is drawn by GPUI, the \
same UI framework the desktop app uses, running as WebAssembly and painting with WebGPU (or WebGL2 when the browser \
has no WebGPU).";

pub fn chats() -> Vec<ChatSummary> {
    [
        ("preview-1", "Plan the launch week"),
        ("preview-2", "Summarise the Gateway changes"),
        ("preview-3", "Draft the release notes"),
    ]
    .into_iter()
    .map(|(id, title)| ChatSummary {
        id: id.into(),
        title: title.into(),
        updated_at: String::new(),
    })
    .collect()
}

pub fn messages(id: &str) -> Vec<Message> {
    let pairs: &[(&str, &str)] = match id {
        "preview-1" => &[
            ("user", "What should we ship first in launch week?"),
            (
                "assistant",
                "Start with the pieces people touch on day one: sign-in, the first chat and the install. Then the pieces that make them come back: shared chats and the catalog.",
            ),
        ],
        "preview-2" => &[
            ("user", "Summarise this week's Gateway changes."),
            (
                "assistant",
                "Three things changed: chat history is kept per machine, catalog items have signed install links, and the referral handles are live in production.",
            ),
        ],
        _ => &[
            ("user", "Draft the release notes for the desktop beta."),
            (
                "assistant",
                "Nexus Desktop beta: faster chat rendering, a new settings layout, and Code sessions that resume after a restart.",
            ),
        ],
    };
    pairs
        .iter()
        .map(|(role, content)| Message {
            role: (*role).into(),
            content: (*content).into(),
        })
        .collect()
}
