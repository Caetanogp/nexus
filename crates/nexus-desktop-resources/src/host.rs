//! What the Resources page asks of the app: the sessions on this computer, the folders Nexus keeps, and the actions it
//! runs. The app implements [`ResourcesHost`] over its session list and its `Projects`; tests use a fake.

use std::collections::HashMap;

use gpui_kit::{App, Context, Subscription, Window};
use nexus_workbench::cleanup::Listed;
use nexus_workbench::idle_hold::Hold;

use crate::disk_scan::Roots;
use crate::page::ResourcesPage;

/// An answer that comes later: the app's `code_run::Answer`.
pub type Reply<T> = futures::channel::oneshot::Receiver<Result<T, String>>;

/// One Code session on this computer, as the page lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    /// Its project's name.
    pub project: String,
    /// Its worktree's branch, when it has a worktree.
    pub branch: Option<String>,
    /// The session that started it; None for one the person started.
    pub parent: Option<String>,
    /// A turn runs now.
    pub working: bool,
    /// Its agent process runs.
    pub live: bool,
    pub archived: bool,
    /// Work its agent left running past its turn.
    pub background: usize,
    /// When it last changed (ms since the epoch).
    pub updated_at: i64,
}

pub trait ResourcesHost: 'static {
    /// The Code sessions of this computer: a server's or a cloud machine's are not here.
    fn sessions(&self, cx: &App) -> Vec<SessionRow>;
    /// The session list has been read: an empty [`ResourcesHost::sessions`] then means none, not "still reading".
    fn sessions_loaded(&self, cx: &App) -> bool;
    /// Call [`ResourcesPage::sessions_changed`] whenever the session list may have changed, until the subscription
    /// drops. Keep it cheap: skip changes that leave the list as it was.
    fn observe_sessions(&self, cx: &mut Context<ResourcesPage>) -> Subscription;
    /// The folders Nexus keeps on this computer.
    fn roots(&self, cx: &App) -> Roots;
    /// Every worktree, as Settings › Projects & worktrees lists them.
    fn worktrees(&self, cx: &App) -> Reply<Vec<Listed>>;
    /// Why each live session stays loaded.
    fn idle_holds(&self, cx: &App) -> Reply<HashMap<String, Hold>>;
    /// Stop a session's agent and its subsessions; it resumes on the next message. The session list shows the change.
    fn stop(&self, id: &str, cx: &mut App);
    /// Archive a session, as its menu in the sidebar does. The session list shows the change.
    fn archive(&self, id: &str, window: &mut Window, cx: &mut App);
    /// Remove a worktree, keeping its branch, unless that would lose work.
    fn remove_worktree(&self, listed: Listed, cx: &mut App) -> Reply<()>;
    /// Remove a worktree's build output. The bytes freed.
    fn clear_output(&self, path: String, cx: &mut App) -> Reply<u64>;
    /// Stop one command of a session, and what it started.
    fn stop_process(&self, id: String, pid: u32, cx: &mut App) -> Reply<()>;
    fn open_session(&self, id: &str, window: &mut Window, cx: &mut App);
    /// Show a folder in the system's file manager.
    fn show_in_files(&self, path: &str, cx: &mut App);
    /// Settings › Projects & worktrees.
    fn open_worktree_settings(&self, window: &mut Window, cx: &mut App);
    /// Leave the page, as its ✕ does.
    fn close(&self, window: &mut Window, cx: &mut App);
}
