//! What a side chat asks of the window that shows it: the mic's state and buttons, the "@" menu's sessions and folder,
//! the composer's mention pills, and the account's Gateway for voice. The side chat holds a [`SideHost`], not the
//! workspace, so it reads only these. The workspace is the one host (`bind_workspace`).
use super::{SideChat, Workspace};
use crate::code::CodeSession;
use crate::gateway::account::AccountGateway;
use crate::voice::mic::{Field, NoteLink};
use crate::voice::mic_view::{MicActions, MicLook};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::*;
use std::path::PathBuf;

pub(in crate::workspace) trait SideHost {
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

impl SideHost for WeakEntity<Workspace> {
    fn alive(&self, _: &App) -> bool {
        self.upgrade().is_some()
    }

    fn mic(&self, chat: EntityId, field: Field, cx: &App) -> Option<(MicLook, Option<&'static str>)> {
        let workspace = self.upgrade()?;
        let workspace = workspace.read(cx);
        let state = &workspace.dictation;
        Some((
            state.look(Some(chat), field, state.side_menu_open(chat)),
            workspace.account_control_reason(),
        ))
    }

    fn mic_actions(&self, chat: WeakEntity<SideChat>, field: Field, input: Entity<TextareaState>) -> MicActions {
        super::super::mic_actions::side_actions(self.clone(), chat, field, input)
    }

    fn listening(&self, chat: EntityId, field: Field, cx: &App) -> bool {
        self.upgrade()
            .is_some_and(|workspace| workspace.read(cx).dictation.listening_in(Some(chat), field))
    }

    fn mic_note(&self, chat: EntityId, field: Field, cx: &App) -> Option<(SharedString, Option<NoteLink>)> {
        self.upgrade()?.read(cx).side_mic_note(chat, field)
    }

    fn follow_note_link(&self, link: NoteLink, cx: &mut App) {
        let _ = self.update(cx, |this, cx| this.follow_note_link(link, cx));
    }

    fn session_folder(&self, id: &str, cx: &App) -> Option<PathBuf> {
        self.upgrade()?.read(cx).session_folder(id)
    }

    fn mention_sessions<'a>(&self, cx: &'a App) -> Vec<(&'a CodeSession, &'a str)> {
        match self.upgrade() {
            Some(workspace) => workspace.read(cx).mention_sessions(),
            None => Vec::new(),
        }
    }

    fn pill_textarea(&self, textarea: Textarea) -> Textarea {
        Workspace::pill_textarea(textarea, self.clone())
    }

    fn account_gateway(&self, cx: &App) -> Option<AccountGateway> {
        self.upgrade()?.read(cx).session_account_gateway()
    }
}

impl SideChat {
    /// `textarea` with its mentions as pills. Before a window shows the side chat, the pills say and open nothing.
    pub(super) fn pill_input(&self, textarea: Textarea) -> Textarea {
        match &self.host {
            Some(host) => host.pill_textarea(textarea),
            None => textarea
                .token(|context, _, cx| super::super::slash::mention::pills::pill(context, |_, _| None, cx))
                .on_token_click(|_, _, _| {}),
        }
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
