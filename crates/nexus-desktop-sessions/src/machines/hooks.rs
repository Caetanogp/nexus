//! The person's hooks (Settings › Hooks) for the sessions on their servers and cloud machines. They run on this
//! computer, while the app is open and connected to the machine, when the session's event reaches it. Which event runs a
//! hook, the checks on what the machine said and the runner are nexus-workbench's (`nexus_workbench::hooks::remote`).
//!
//! Each event runs a hook once: the claim is in this computer's store, which the app writes whether it or its
//! background service owns the store. The service connects to no machine, so it runs none of these.
//!
//! An event from while the app was closed runs nothing. A session's events older than
//! [`remote::FRESH_MS`](nexus_workbench::hooks::remote::FRESH_MS) run nothing either, so a computer that wakes after a
//! night starts no burst.
//!
//! A hook runs in the folder this computer has for the session's repository, else in an empty private folder in the
//! app's data ([`DataFolder::no_folder`]).

use nexus_task::SpawnBoxed;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nexus_desktop_core::machine_label::{Room, machine_label};
use nexus_workbench::event::{Project, StoredEvent, ThreadSummary};
use nexus_workbench::hooks::remote::{self, DataFolder, FRESH_MS};
use nexus_workbench::hooks::{self, Fire, Hook, HookEvent, Ready, Source};
use serde_json::json;

use super::{Machines, Server};
use crate::repo_groups::repo_key;

/// The events whose hooks run at once. The others wait, and run nothing once they are old: a machine that sends
/// events without end starts no more than this.
const AT_ONCE: usize = 8;

/// The events kept while a connect reads the machine's sessions.
const MAX_WAITING: usize = 64;

/// Runs the machines' hooks: where they come from, and the data folder of the store that claims them.
pub struct MachineHooks {
    source: Arc<dyn Source>,
    data: DataFolder,
    slots: tokio::sync::Semaphore,
}

/// An event a hook may run on, with what was known of its session when it came.
#[derive(Debug, Clone)]
pub struct Told {
    fire: Fire,
    machine: String,
    name: String,
    session: ThreadSummary,
    project: Option<Project>,
    /// What finds the project's folder here.
    remotes: Vec<String>,
}

impl MachineHooks {
    pub fn new(source: Arc<dyn Source>, data: PathBuf) -> MachineHooks {
        MachineHooks {
            source,
            data: DataFolder(data),
            slots: tokio::sync::Semaphore::new(AT_ONCE),
        }
    }

    /// The person's own settings.json and the app's data folder. Tests never read them.
    #[cfg(not(any(test, feature = "test-support")))]
    pub fn of_this_app() -> Option<MachineHooks> {
        let source = nexus_desktop_core::hooks::FromSettings {
            path: crate::desktop_settings::file()?,
            notifier: Some(Arc::new(crate::notify::GpuiNotifier)),
        };
        Some(MachineHooks::new(Arc::new(source), crate::paths::data_dir()?))
    }

    async fn run(self: Arc<Self>, told: Told, heard: Instant) {
        let Ok(_slot) = self.slots.acquire().await else {
            return;
        };
        if heard.elapsed() > Duration::from_millis(FRESH_MS as u64) {
            return;
        }
        // The settings, the store and each project's remotes are read from the disk.
        let me = self.clone();
        let Ok(Some((matching, ready))) = nexus_task::spawn_blocking(move || me.ready(told)).await else {
            return;
        };
        let shell = crate::code_run::shell();
        hooks::run_claimed(self.source.as_ref(), &self.data, matching, &ready, &shell).await;
    }

    /// The hooks that match, and the event as they run it. None: nothing to run.
    fn ready(&self, told: Told) -> Option<(Vec<Hook>, Ready)> {
        let matching: Vec<Hook> = self
            .source
            .hooks()
            .matching(told.fire.event)
            .into_iter()
            .cloned()
            .collect();
        if matching.is_empty() {
            return None;
        }
        let said = |error: String| log::warn!("hooks for a machine's session: {error}");
        let projects = self.data.projects().map_err(said).ok()?;
        let here = folder_here(&told.remotes, &projects);
        let no_folder = match here {
            Some(_) => PathBuf::new(),
            None => self.data.no_folder().map_err(said).ok()?,
        };
        let session = remote::Session {
            machine: &told.machine,
            machine_name: &told.name,
            summary: &told.session,
            project: told.project.as_ref(),
            here,
            no_folder: Path::new(&no_folder),
        };
        Some((matching, remote::ready(told.fire, &session)?))
    }
}

/// The project on this computer with the repository `remotes` names, as the sidebar groups them: the first added.
fn folder_here<'a>(remotes: &[String], projects: &'a [Project]) -> Option<&'a Project> {
    let key = repo_key(remotes)?;
    projects
        .iter()
        .find(|project| repo_key(&project.remotes).as_ref() == Some(&key))
}

impl Server {
    fn told(&self, fire: Fire, session: &ThreadSummary) -> Told {
        let project = self
            .projects
            .iter()
            .find(|project| project.id == session.project_id)
            .cloned();
        // The repository the person picked here for a cloud session, before the one its machine names.
        let picked = self.setting.cloud.as_ref().and_then(|cloud| cloud.repo.clone());
        Told {
            fire,
            machine: self.setting.id.clone(),
            name: machine_label(&self.setting, Room::Compact),
            session: session.clone(),
            remotes: match (picked, &project) {
                (Some(repo), _) => vec![repo],
                (None, Some(project)) => project.remotes.clone(),
                (None, None) => Vec::new(),
            },
            project,
        }
    }

    fn told_known(&self, fire: Fire) -> Option<Told> {
        self.threads
            .get(&fire.thread_id)
            .map(|session| self.told(fire, session))
    }

    /// Keeps `after`, a session as the machine pushed it or answered it, and says what changed for its hooks.
    pub(super) fn keep_thread(&mut self, after: ThreadSummary) -> Vec<Told> {
        // While a connect's read is on its way, the change may be from when the link was down.
        let live = self.since_read.is_none();
        if let Some(since) = &mut self.since_read {
            since.threads.insert(after.id.clone());
        }
        let told = self.told_changed(&after, live);
        self.threads.insert(after.id.clone(), after);
        told
    }

    /// What changed in a session since it was last read, before `after` takes its place. A session seen for the first
    /// time changed nothing.
    pub(super) fn told_changed(&self, after: &ThreadSummary, live: bool) -> Vec<Told> {
        let Some(before) = self.threads.get(&after.id) else {
            return Vec::new();
        };
        remote::changed(before, after, live, nexus_workbench::now_ms())
            .into_iter()
            .map(|fire| self.told(fire, after))
            .collect()
    }

    /// A session's event, pushed or caught up after a drop.
    pub(super) fn told_event(&mut self, stored: &StoredEvent) -> Option<Told> {
        let fire = hooks::fire_for(&stored.thread_id, stored)?;
        if !remote::fresh_now(stored.at) {
            return None;
        }
        if !self.threads.contains_key(&fire.thread_id) {
            // The connect's read brings its session: the event waits for it.
            if let Some(since) = &mut self.since_read
                && since.waiting.len() < MAX_WAITING
            {
                since.waiting.push(fire);
            }
            return None;
        }
        self.told_known(fire)
    }

    /// The events that waited for the connect's read.
    pub(super) fn told_waiting(&self, waiting: Vec<Fire>) -> Vec<Told> {
        waiting.into_iter().filter_map(|fire| self.told_known(fire)).collect()
    }

    /// A cloud machine's own session, archived by deleting the machine. One asleep since the app started was not read:
    /// its id and title are the ones this computer keeps.
    fn told_archive(&self) -> Option<Told> {
        let cloud = self.setting.cloud.as_ref()?;
        let read = cloud
            .thread_id
            .as_ref()
            .and_then(|id| self.threads.get(id))
            .or_else(|| {
                self.threads
                    .values()
                    .filter(|thread| thread.parent_thread_id.is_none() && !thread.side_chat)
                    .min_by_key(|thread| thread.created_at)
            })
            .cloned();
        let session = match read {
            Some(session) => session,
            None => {
                let id = cloud.thread_id.as_ref().or(cloud.session_id.as_ref())?;
                unread(id, cloud.title.as_deref().unwrap_or_default())?
            }
        };
        if session.archived {
            return None;
        }
        // The machine goes once, so the key needs no time.
        let fire = Fire::plain(HookEvent::Archived, &session.id, "with its machine".into());
        Some(self.told(fire, &session))
    }
}

/// A session known only by its id and title.
fn unread(id: &str, title: &str) -> Option<ThreadSummary> {
    serde_json::from_value(json!({
        "id": id, "projectId": "", "title": title, "agent": "claude", "model": null, "permissionMode": "default",
        "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
        "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
    }))
    .ok()
}

impl Machines {
    /// The machines' hooks run from now on. Without this, none runs.
    pub fn set_hooks(&self, hooks: MachineHooks) {
        let _ = self.hooks.set(Arc::new(hooks));
    }

    pub(crate) fn run_hooks(&self, told: impl IntoIterator<Item = Told>) {
        let Some(hooks) = self.hooks.get() else {
            return;
        };
        for told in told {
            self.runtime.spawn_boxed(hooks.clone().run(told, Instant::now()));
        }
    }

    /// A check failed on the pull request of session `thread`. This computer's watch saw it, so its machine is not
    /// told.
    pub fn check_failed(&self, machine: &str, thread: &str, name: &str, url: Option<&str>) {
        let told = self.with_server(machine, |server| {
            server.told_known(Fire::check_failed(thread, name, url))
        });
        self.run_hooks(told.flatten());
    }

    /// Cloud machine `machine`'s session as its archive tells it, read before the machine is deleted.
    pub(crate) fn archive_told(&self, machine: &str) -> Option<Told> {
        self.with_server(machine, |server| server.told_archive()).flatten()
    }
}

#[cfg(test)]
#[path = "hooks_tests.rs"]
mod tests;
