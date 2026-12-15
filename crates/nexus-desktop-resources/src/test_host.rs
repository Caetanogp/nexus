//! A fake [`ResourcesHost`] for the page's tests: given sessions and worktrees, and a log of what the page asked.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Window};
use nexus_workbench::cleanup::Listed;
use nexus_workbench::idle_hold::Hold;

use crate::disk_scan::Roots;
use crate::host::{Reply, ResourcesHost, SessionRow};
use crate::page::ResourcesPage;

#[derive(Default)]
pub struct FakeHost {
    pub sessions: RefCell<Vec<SessionRow>>,
    /// The session list is still being read, as the window's before its first read lands.
    pub unread: Cell<bool>,
    pub worktrees: RefCell<Vec<Listed>>,
    pub holds: RefCell<HashMap<String, Hold>>,
    /// Hold back the idle-holds answers: the page waits for them.
    pub hold_back: Cell<bool>,
    /// The answers held back, kept open.
    held: RefCell<Vec<HoldsAnswer>>,
    /// What the page asked, in order: `stop t_a`, `archive t_a`, `clear /w`…
    pub asked: RefCell<Vec<String>>,
    /// What the page observes for session changes, made on its first observation.
    changes: RefCell<Option<Entity<Changes>>>,
}

/// The fake's "the session list changed" signal.
struct Changes;

type HoldsAnswer = futures::channel::oneshot::Sender<Result<HashMap<String, Hold>, String>>;

fn answer<T>(value: Result<T, String>) -> Reply<T> {
    let (send, receive) = futures::channel::oneshot::channel();
    let _ = send.send(value);
    receive
}

impl FakeHost {
    pub fn with(sessions: Vec<SessionRow>) -> Rc<Self> {
        Rc::new(Self {
            sessions: RefCell::new(sessions),
            ..Self::default()
        })
    }

    /// The window's session list changes: the page hears it with no sample.
    pub fn set_sessions(&self, sessions: Vec<SessionRow>, unread: bool, cx: &mut App) {
        *self.sessions.borrow_mut() = sessions;
        self.unread.set(unread);
        let changes = self.changes.borrow().clone();
        if let Some(changes) = changes {
            changes.update(cx, |_, cx| cx.notify());
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    fn ask(&self, what: String) {
        self.asked.borrow_mut().push(what);
    }
}

/// A session row for tests.
pub fn session(id: &str, working: bool, live: bool, worktree: bool) -> SessionRow {
    SessionRow {
        id: id.into(),
        title: format!("Session {id}"),
        project: "Nexus".into(),
        branch: worktree.then(|| format!("nexus/{id}")),
        working,
        live,
        ..SessionRow::default()
    }
}

impl ResourcesHost for FakeHost {
    fn sessions(&self, _: &App) -> Vec<SessionRow> {
        self.sessions.borrow().clone()
    }

    fn sessions_loaded(&self, _: &App) -> bool {
        !self.unread.get()
    }

    fn observe_sessions(&self, cx: &mut Context<ResourcesPage>) -> Subscription {
        let changes = self
            .changes
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|_| Changes))
            .clone();
        cx.observe(&changes, |page, _, cx| page.sessions_changed(cx))
    }

    fn roots(&self, _: &App) -> Roots {
        Roots::default()
    }

    fn worktrees(&self, _: &App) -> Reply<Vec<Listed>> {
        answer(Ok(self.worktrees.borrow().clone()))
    }

    fn idle_holds(&self, _: &App) -> Reply<HashMap<String, Hold>> {
        if self.hold_back.get() {
            let (send, receive) = futures::channel::oneshot::channel();
            self.held.borrow_mut().push(send);
            return receive;
        }
        answer(Ok(self.holds.borrow().clone()))
    }

    fn stop(&self, id: &str, _: &mut App) {
        self.ask(format!("stop {id}"));
    }

    fn archive(&self, id: &str, _: &mut Window, _: &mut App) {
        self.ask(format!("archive {id}"));
    }

    fn remove_worktree(&self, listed: Listed, _: &mut App) -> Reply<()> {
        self.ask(format!("remove {}", listed.path));
        answer(Ok(()))
    }

    fn clear_output(&self, path: String, _: &mut App) -> Reply<u64> {
        self.ask(format!("clear {path}"));
        answer(Ok(0))
    }

    fn stop_process(&self, id: String, pid: u32, _: &mut App) -> Reply<()> {
        self.ask(format!("stop {id} {pid}"));
        answer(Ok(()))
    }

    fn open_session(&self, id: &str, _: &mut Window, _: &mut App) {
        self.ask(format!("open {id}"));
    }

    fn show_in_files(&self, path: &str, _: &mut App) {
        self.ask(format!("files {path}"));
    }

    fn open_worktree_settings(&self, _: &mut Window, _: &mut App) {
        self.ask("settings".into());
    }

    fn close(&self, _: &mut Window, _: &mut App) {
        self.ask("close".into());
    }
}
