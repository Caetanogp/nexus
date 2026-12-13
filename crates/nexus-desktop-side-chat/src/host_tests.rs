//! The side chat reads the window only through its host: a fake host drives it with no workspace.
use super::SideHost;
use crate::code::CodeSession;
use crate::gateway::account::AccountGateway;
use crate::{SideChat, SideEvent};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::{App, Entity, EntityId, SharedString, TestAppContext, WeakEntity};
use nexus_desktop_sessions::runs::Runs;
use nexus_desktop_voice::mic::{Field, NoteLink};
use nexus_desktop_voice::mic_view::{MicActions, MicLook};
use nexus_workbench::event::ThreadSummary;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// A host whose mic listens in one field, and that records which side chat asked.
struct Fake {
    listens_in: Field,
    asked: RefCell<Vec<EntityId>>,
}

impl SideHost for Fake {
    fn alive(&self, _: &App) -> bool {
        true
    }
    fn mic(&self, _: EntityId, _: Field, _: &App) -> Option<(MicLook, Option<&'static str>)> {
        None
    }
    fn mic_actions(&self, _: WeakEntity<SideChat>, _: Field, _: Entity<TextareaState>) -> MicActions {
        unreachable!("no mic is drawn")
    }
    fn listening(&self, chat: EntityId, field: Field, _: &App) -> bool {
        self.asked.borrow_mut().push(chat);
        field == self.listens_in
    }
    fn mic_note(&self, _: EntityId, _: Field, _: &App) -> Option<(SharedString, Option<NoteLink>)> {
        None
    }
    fn follow_note_link(&self, _: NoteLink, _: &mut App) {}
    fn session_folder(&self, _: &str, _: &App) -> Option<PathBuf> {
        None
    }
    fn mention_sessions<'a>(&self, _: &'a App) -> Vec<(&'a CodeSession, &'a str)> {
        Vec::new()
    }
    fn pill_textarea(&self, textarea: Textarea) -> Textarea {
        textarea
    }
    fn account_gateway(&self, _: &App) -> Option<AccountGateway> {
        None
    }
}

fn summary() -> ThreadSummary {
    serde_json::from_value(serde_json::json!({
        "id": "side", "projectId": "p", "title": "A question", "agent": "codex", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "createdAt": 100, "updatedAt": 100, "archived": false,
        "sideChat": true, "sourceThreadId": "parent"
    }))
    .expect("side chat summary")
}

/// Esc in the editor for each host, and whether it stopped dictation.
fn escape_stops(host: Option<Rc<Fake>>, cx: &mut TestAppContext) -> (bool, Option<EntityId>) {
    cx.update(gpui_kit::init);
    let (chat, cx) =
        cx.add_window_view(|window, cx| SideChat::new(summary(), "Parent".into(), Runs::isolated(), window, cx));
    let stopped = Rc::new(RefCell::new(false));
    let seen = stopped.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&chat, move |_, event: &SideEvent, _| {
            if matches!(event, SideEvent::StopEditDictation) {
                *seen.borrow_mut() = true;
            }
        })
    });
    chat.update_in(cx, |chat, window, cx| {
        chat.host = host.map(|host| host as Rc<dyn SideHost>);
        chat.editor_escape(window, cx);
    });
    cx.run_until_parked();
    let stopped = *stopped.borrow();
    (stopped, Some(chat.entity_id()))
}

#[gpui_kit::test]
fn esc_in_the_editor_stops_dictation_only_when_the_host_says_the_editor_listens(cx: &mut TestAppContext) {
    let listening = Rc::new(Fake {
        listens_in: Field::Editor,
        asked: RefCell::default(),
    });
    let (stopped, chat) = escape_stops(Some(listening.clone()), cx);
    assert!(stopped);
    assert_eq!(listening.asked.borrow().as_slice(), &[chat.unwrap()]);

    let elsewhere = Rc::new(Fake {
        listens_in: Field::Composer,
        asked: RefCell::default(),
    });
    assert!(!escape_stops(Some(elsewhere), cx).0);
    assert!(
        !escape_stops(None, cx).0,
        "a side chat no window shows has no dictation to stop"
    );
}
