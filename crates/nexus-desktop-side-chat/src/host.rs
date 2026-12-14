//! What a side chat asks of the window that shows it: the mic's state and buttons, the "@" menu's sessions and folder,
//! the composer's mention pills, and the account's Gateway for voice. The side chat holds a [`SideHost`], not the
//! workspace, so it reads only these. The app's workspace is the one host (`bind_host`).
use super::SideChat;
use crate::code::CodeSession;
use crate::gateway::account::AccountGateway;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::*;
use nexus_desktop_voice::mic::{Field, NoteLink};
use nexus_desktop_voice::mic_view::{MicActions, MicLook};
use std::path::PathBuf;

pub trait SideHost {
    /// Whether the window is still there. A side chat whose window is gone reads nothing from it.
    fn alive(&self, cx: &App) -> bool;
    /// The mic's look in the side chat `chat`'s `field`, and why it is off, if it is.
    fn mic(&self, chat: EntityId, field: Field, cx: &App) -> Option<(MicLook, Option<&'static str>)>;
    /// The presses of the mic in `chat`'s `field`, writing into `input`.
    fn mic_actions(&self, chat: WeakEntity<SideChat>, field: Field, input: Entity<TextareaState>) -> MicActions;
    /// Whether the mic listens in `chat`'s `field`.
    fn listening(&self, chat: EntityId, field: Field, cx: &App) -> bool;
    /// Dictation's note and its link for `chat`'s `field`, while the dictation is its.
    fn mic_note(&self, chat: EntityId, field: Field, cx: &App) -> Option<(SharedString, Option<NoteLink>)>;
    /// Follow a dictation note's link.
    fn follow_note_link(&self, link: NoteLink, cx: &mut App);
    /// The folder of the session `id`.
    fn session_folder(&self, id: &str, cx: &App) -> Option<PathBuf>;
    /// The sessions the "@" menu lists.
    fn mention_sessions<'a>(&self, cx: &'a App) -> Vec<(&'a CodeSession, &'a str)>;
    /// `textarea` drawing its mentions as pills that say and open what they name.
    fn pill_textarea(&self, textarea: Textarea) -> Textarea;
    /// The signed-in account's Gateway, for a voice call.
    fn account_gateway(&self, cx: &App) -> Option<AccountGateway>;
}

impl SideChat {
    /// `textarea` with its mentions as pills. Before a window shows the side chat, the pills say and open nothing.
    pub(super) fn pill_input(&self, textarea: Textarea) -> Textarea {
        match &self.host {
            Some(host) => host.pill_textarea(textarea),
            None => textarea
                .token(|context, _, cx| nexus_desktop_composer::mention::pills::pill(context, |_, _| None, cx))
                .on_token_click(|_, _, _| {}),
        }
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
