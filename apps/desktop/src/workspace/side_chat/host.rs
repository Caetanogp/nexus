//! The workspace as its side chats' host (`nexus_desktop_side_chat::host::SideHost`).
use super::{SideChat, SideHost, Workspace};
use crate::code::CodeSession;
use crate::gateway::account::AccountGateway;
use crate::voice::mic::{Field, NoteLink};
use crate::voice::mic_view::{MicActions, MicLook};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::*;
use std::path::PathBuf;

/// The window as a side chat's host.
pub(super) struct WindowHost(pub(super) WeakEntity<Workspace>);

impl SideHost for WindowHost {
    fn alive(&self, _: &App) -> bool {
        self.0.upgrade().is_some()
    }

    fn mic(&self, chat: EntityId, field: Field, cx: &App) -> Option<(MicLook, Option<&'static str>)> {
        let workspace = self.0.upgrade()?;
        let workspace = workspace.read(cx);
        let state = &workspace.dictation;
        Some((
            state.look(Some(chat), field, state.side_menu_open(chat)),
            workspace.account_control_reason(),
        ))
    }

    fn mic_actions(&self, chat: WeakEntity<SideChat>, field: Field, input: Entity<TextareaState>) -> MicActions {
        super::super::mic_actions::side_actions(self.0.clone(), chat, field, input)
    }

    fn listening(&self, chat: EntityId, field: Field, cx: &App) -> bool {
        self.0
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).dictation.listening_in(Some(chat), field))
    }

    fn mic_note(&self, chat: EntityId, field: Field, cx: &App) -> Option<(SharedString, Option<NoteLink>)> {
        self.0.upgrade()?.read(cx).side_mic_note(chat, field)
    }

    fn follow_note_link(&self, link: NoteLink, cx: &mut App) {
        let _ = self.0.update(cx, |this, cx| this.follow_note_link(link, cx));
    }

    fn session_folder(&self, id: &str, cx: &App) -> Option<PathBuf> {
        self.0.upgrade()?.read(cx).session_folder(id)
    }

    fn mention_sessions<'a>(&self, cx: &'a App) -> Vec<(&'a CodeSession, &'a str)> {
        match self.0.upgrade() {
            Some(workspace) => workspace.read(cx).mention_sessions(),
            None => Vec::new(),
        }
    }

    fn pill_textarea(&self, textarea: Textarea) -> Textarea {
        Workspace::pill_textarea(textarea, self.0.clone())
    }

    fn account_gateway(&self, cx: &App) -> Option<AccountGateway> {
        self.0.upgrade()?.read(cx).session_account_gateway()
    }
}
