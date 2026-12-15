//! The window as the Resources page's host (`nexus-desktop-resources`, `host.rs`): this computer's Code sessions, the
//! folders Nexus keeps, and the actions, through the runner's `Projects` and the session list's own Stop and Archive.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;
use nexus_desktop_models::code_sessions::{CodeSession, Status};
use nexus_desktop_resources::disk_scan::Roots;
use nexus_desktop_resources::host::{Reply, ResourcesHost, SessionRow};
use nexus_desktop_resources::page::ResourcesPage;
use nexus_workbench::cleanup::Listed;
use nexus_workbench::idle_hold::Hold;

use super::Workspace;

/// The window as the page's host. Weak: the page lives in the window's view.
pub(super) struct WindowResources(pub(super) WeakEntity<Workspace>);

/// An answer that never comes: the window closed, or no runner owns the store.
fn refused<T>(why: &str) -> Reply<T> {
    let (send, receive) = futures::channel::oneshot::channel();
    let _ = send.send(Err(why.to_string()));
    receive
}

const NO_RUNNER: &str = "This build does not run the Code sessions here.";

/// A session as the page lists it.
pub(super) fn row(project: &str, session: &CodeSession) -> SessionRow {
    SessionRow {
        id: session.id.clone(),
        title: session.title.clone(),
        project: project.to_string(),
        branch: session.has_worktree.then(|| session.branch.clone()).flatten(),
        parent: session.parent.clone(),
        working: matches!(session.status, Status::Running),
        live: session.live,
        archived: session.archived,
        background: session.background_total,
        updated_at: session.updated_at,
    }
}

/// The worktrees and reviews folders the settings choose, as last read. Reading the settings is a file read, so it
/// runs on the background executor ([`refresh_folders`]), never in `roots`.
static FOLDERS: std::sync::Mutex<Option<(std::path::PathBuf, std::path::PathBuf)>> = std::sync::Mutex::new(None);

fn read_folders() -> std::sync::MutexGuard<'static, Option<(std::path::PathBuf, std::path::PathBuf)>> {
    FOLDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Read the folders from the settings off the UI thread as the page opens. When they differ from what the page
/// measured with (or it measured before the first read), measure again.
fn refresh_folders(cx: &mut Context<ResourcesPage>) {
    cx.spawn(async move |page, cx| {
        let read = cx
            .background_executor()
            .spawn(async { nexus_desktop_sessions::code_run::worktree_roots_of(&crate::desktop_settings::load()) })
            .await;
        let changed = {
            let mut folders = read_folders();
            let changed = folders.as_ref() != Some(&read);
            *folders = Some(read);
            changed
        };
        if changed {
            page.update(cx, |page, cx| page.rescan(cx)).ok();
        }
    })
    .detach();
}

/// What the page's rows read from the window, hashed: the same hash means the same rows. It reads each field once and
/// allocates nothing, so it can run on every notify of the window.
fn fingerprint(workspace: &Workspace) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let session = |hasher: &mut std::collections::hash_map::DefaultHasher, session: &CodeSession| {
        session.id.hash(hasher);
        session.title.hash(hasher);
        session.project_id.hash(hasher);
        session.machine.is_none().hash(hasher);
        session.has_worktree.hash(hasher);
        session.branch.hash(hasher);
        session.parent.hash(hasher);
        matches!(session.status, Status::Running).hash(hasher);
        session.live.hash(hasher);
        session.archived.hash(hasher);
        session.background_total.hash(hasher);
        session.updated_at.hash(hasher);
    };
    (workspace.code_scope.is_none() || workspace.code_list.loaded).hash(&mut hasher);
    for project in &workspace.projects {
        project.id.hash(&mut hasher);
        project.name.hash(&mut hasher);
        project.machine.is_none().hash(&mut hasher);
        project.sessions.len().hash(&mut hasher);
        for each in &project.sessions {
            session(&mut hasher, each);
        }
    }
    workspace.code_list.archived.len().hash(&mut hasher);
    for each in &workspace.code_list.archived {
        session(&mut hasher, each);
    }
    hasher.finish()
}

impl WindowResources {
    fn projects(&self, cx: &App) -> Option<nexus_desktop_sessions::code_run::Projects> {
        let workspace = self.0.upgrade()?;
        workspace.read(cx).runner.as_ref().map(|runner| runner.projects())
    }
}

impl ResourcesHost for WindowResources {
    fn sessions(&self, cx: &App) -> Vec<SessionRow> {
        let Some(workspace) = self.0.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let mut rows: Vec<SessionRow> = workspace
            .projects
            .iter()
            .filter(|project| project.machine.is_none())
            .flat_map(|project| project.sessions.iter().map(|session| row(&project.name, session)))
            .collect();
        let listed: std::collections::HashSet<String> = rows.iter().map(|row| row.id.clone()).collect();
        rows.extend(
            workspace
                .code_list
                .archived
                .iter()
                .filter(|session| session.machine.is_none() && !listed.contains(&session.id))
                .map(|session| {
                    let project = workspace
                        .projects
                        .iter()
                        .find(|project| project.id == session.project_id)
                        .map_or("", |project| project.name.as_str());
                    row(project, session)
                }),
        );
        rows
    }

    fn sessions_loaded(&self, cx: &App) -> bool {
        self.0.upgrade().is_none_or(|workspace| {
            let workspace = workspace.read(cx);
            // With no store open, nothing is read, so nothing is waited for (as `sidebar_loading`).
            workspace.code_scope.is_none() || workspace.code_list.loaded
        })
    }

    fn observe_sessions(&self, cx: &mut Context<ResourcesPage>) -> Subscription {
        let Some(workspace) = self.0.upgrade() else {
            return Subscription::new(|| {});
        };
        refresh_folders(cx);
        // The window notifies often: the page reads the list again only when what it lists changed.
        let mut last = None;
        cx.observe(&workspace, move |page, workspace, cx| {
            let now = fingerprint(workspace.read(cx));
            if last.replace(now) != Some(now) {
                page.sessions_changed(cx);
            }
        })
    }

    /// The folders from the settings as last read off the UI thread ([`refresh_folders`]). Before the first read lands,
    /// the worktree folders are unknown; the read then measures again.
    fn roots(&self, _: &App) -> Roots {
        let folders = read_folders().clone();
        let paths = nexus_desktop_services::paths::data_dir().into_iter();
        Roots {
            worktrees: folders.as_ref().map(|(worktrees, _)| worktrees.clone()),
            reviews: folders.map(|(_, reviews)| reviews),
            data: paths.collect(),
            cache: vec![nexus_desktop_services::paths::cache_dir()],
        }
    }

    fn worktrees(&self, cx: &App) -> Reply<Vec<Listed>> {
        self.projects(cx)
            .map_or_else(|| refused(NO_RUNNER), |projects| projects.worktrees())
    }

    fn idle_holds(&self, cx: &App) -> Reply<HashMap<String, Hold>> {
        self.projects(cx)
            .map_or_else(|| refused(NO_RUNNER), |projects| projects.idle_holds())
    }

    fn stop(&self, id: &str, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else { return };
        if let Some(runs) = workspace.read(cx).runs(id) {
            runs.stop(id.to_string());
        }
    }

    fn archive(&self, id: &str, window: &mut Window, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else { return };
        workspace.update(cx, |workspace, cx| {
            workspace.archive_with_subsessions(id.to_string(), window, cx)
        });
    }

    fn remove_worktree(&self, listed: Listed, cx: &mut App) -> Reply<()> {
        self.projects(cx)
            .map_or_else(|| refused(NO_RUNNER), |projects| projects.remove_worktree(listed))
    }

    fn clear_output(&self, path: String, cx: &mut App) -> Reply<u64> {
        self.projects(cx)
            .map_or_else(|| refused(NO_RUNNER), |projects| projects.clear_build_output(path))
    }

    fn stop_process(&self, id: String, pid: u32, cx: &mut App) -> Reply<()> {
        self.projects(cx)
            .map_or_else(|| refused(NO_RUNNER), |projects| projects.stop_process(id, pid))
    }

    fn open_session(&self, id: &str, window: &mut Window, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else { return };
        workspace.update(cx, |workspace, cx| workspace.open_code(id, window, cx));
    }

    fn show_in_files(&self, path: &str, cx: &mut App) {
        cx.open_with_system(std::path::Path::new(path));
    }

    fn open_worktree_settings(&self, window: &mut Window, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else { return };
        workspace.update(cx, |workspace, cx| {
            workspace.open_settings(
                super::SettingsSection::Page(crate::pages::PageId::Worktrees),
                window,
                cx,
            )
        });
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else { return };
        workspace.update(cx, |workspace, cx| workspace.close_resources(window, cx));
    }
}

/// The window `workspace` as the page's host.
pub(super) fn host(workspace: &Entity<Workspace>) -> Rc<dyn ResourcesHost> {
    Rc::new(WindowResources(workspace.downgrade()))
}
