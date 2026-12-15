//! A fake [`ResourcesHost`] for the page's tests: given sessions and worktrees, and a log of what the page asked.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, Window};
use nexus_workbench::cleanup::Listed;
use nexus_workbench::idle_hold::Hold;

use crate::disk_scan::Roots;
use crate::host::{Reply, ResourcesHost, SessionRow};

#[derive(Default)]
pub struct FakeHost {
    pub sessions: RefCell<Vec<SessionRow>>,
    pub worktrees: RefCell<Vec<Listed>>,
    pub holds: RefCell<HashMap<String, Hold>>,
    /// What the page asked, in order: `stop t_a`, `archive t_a`, `clear /w`…
    pub asked: RefCell<Vec<String>>,
}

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

    fn roots(&self, _: &App) -> Roots {
        Roots::default()
    }

    fn worktrees(&self, _: &App) -> Reply<Vec<Listed>> {
        answer(Ok(self.worktrees.borrow().clone()))
    }

    fn idle_holds(&self, _: &App) -> Reply<HashMap<String, Hold>> {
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
