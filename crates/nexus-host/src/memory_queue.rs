//! A cloud machine's note changes while no app of the person's is connected. The agents' `remember`, `edit` and `forget`
//! wait in the host's folder (`memory-queue.json`, `nexus_agent_memory::ChangeQueue`), so they outlive a host restart
//! and the machine's sleep. They go only when the machine is deleted.
//!
//! - The host answers the agents' `recall` from the copy ([`MemoryQueue::recall`]), never the app.
//! - The notes' copy shows the waiting changes at once. Each fresh copy from an app gets them on top
//!   ([`MemoryQueue::install`]), so a copy from an app that takes no changes hides none of them.
//! - The person's app takes them at its next connect, oldest first (`host_memory_changes`). A change goes only once the
//!   app said it is done with it.
//! - A change to a note that has a change waiting waits behind it, also while an app is connected: the app does not have
//!   that note yet, or has an older version of it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use nexus_agent_memory::{ChangeQueue, CloudNotes, QueuedChange, Repository, Store, tools};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::files::Paths;
use crate::server::{Peer, Server};

/// A session's agent and folder, by the session's id.
pub type SessionOf = Arc<dyn Fn(&str) -> Option<(String, PathBuf)> + Send + Sync>;

pub struct MemoryQueue {
    queue: ChangeQueue,
    /// The notes' read-only copy, which the agents' `recall` reads.
    copy: Store,
    session: SessionOf,
    /// Held while the queue and the copy change, so both tell the same.
    held: Mutex<()>,
}

impl MemoryQueue {
    pub fn new(queue: PathBuf, copy: PathBuf, session: SessionOf) -> Self {
        Self {
            queue: ChangeQueue::new(queue),
            copy: Store::new(copy),
            session,
            held: Mutex::default(),
        }
    }

    /// The queue in the host's folder, with the sessions in `sessions`.
    pub(crate) fn of_machine(paths: &Paths, sessions: nexus_workbench::store::Store) -> Self {
        let sessions = Mutex::new(sessions);
        let session = move |thread: &str| {
            let sessions = sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let agent = sessions.thread(thread).ok()??.summary.agent.as_str().to_string();
            let folder = nexus_workbench::reader::folder(&sessions, thread).ok()?;
            Some((agent, folder.path))
        };
        Self::new(paths.memory_queue(), paths.memory_copy(), Arc::new(session))
    }

    fn hold(&self) -> MutexGuard<'_, ()> {
        self.held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The answer to session `thread`'s write `message`, when it waits here. None: it goes to the app, which is
    /// `connected`.
    pub(crate) fn answer(&self, thread: &str, message: &Value, connected: bool) -> Option<Value> {
        let (name, arguments) = (&message["params"]["name"], &message["params"]["arguments"]);
        let name = name.as_str().unwrap_or_default();
        // Found before the lock: the repository takes a `git` call.
        let (agent, repository) = match (self.session)(thread) {
            Some((agent, folder)) if !connected => (agent, hosted(&folder)),
            Some((agent, _)) => (agent, None),
            None => ("agent".to_string(), None),
        };
        let _held = self.hold();
        if connected && !self.has_waiting(arguments) {
            return None;
        }
        let kept = self.keep(name, arguments, repository.as_ref(), (&agent, thread));
        Some(nexus_workbench::memory::kept(message, kept))
    }

    /// The answer to session `thread`'s `recall` `message`: the copy, with the changes that wait on top, as the session
    /// would read it in its own folder. The host answers it whether or not an app is connected. A session the host
    /// can't find gets an error with no result, so it reads the copy itself, as before.
    pub(crate) fn recall(&self, thread: &str, message: &Value) -> Value {
        let Some((agent, folder)) = (self.session)(thread) else {
            return json!({"jsonrpc": "2.0", "id": message["id"],
                          "error": {"code": -32602, "message": "this machine has no such session"}});
        };
        let session = tools::Session::on_copy(self.copy.clone(), &folder, agent, thread.to_string());
        let _held = self.hold();
        nexus_workbench::memory::kept(message, session.call("recall", &message["params"]["arguments"]))
    }

    /// Whether the note that `arguments` name has a change waiting.
    fn has_waiting(&self, arguments: &Value) -> bool {
        let Some(id) = arguments["id"].as_str() else {
            return false;
        };
        self.queue.changes().is_ok_and(|changes| {
            changes
                .iter()
                .any(|change| change.note().to_string().eq_ignore_ascii_case(id.trim()))
        })
    }

    fn keep(
        &self,
        name: &str,
        arguments: &Value,
        repository: Option<&Repository>,
        session: (&str, &str),
    ) -> Result<Value, String> {
        let failed = |error: std::io::Error| format!("The note was not saved: {error}");
        let shown = self.copy.copied_notes().map_err(failed)?;
        let change = QueuedChange::from_call(name, arguments, &shown.notes, repository, session)?;
        let note = change.note();
        self.queue.push(change)?;
        // On disk from here: the change is kept even if the copy can't show it now.
        let changes = self.queue.changes().map_err(failed)?;
        if let Err(error) = self.show(shown, &changes) {
            eprintln!("nexus-host: the notes' copy does not show a kept change yet: {error}");
        }
        Ok(json!({ "id": note, "kept": tools::QUEUED }))
    }

    /// Makes the copy `notes` with `changes` on top.
    fn show(&self, notes: CloudNotes, changes: &[QueuedChange]) -> std::io::Result<()> {
        self.copy.install_copy(&notes.with_queued(changes))
    }

    /// The app sent the fresh copy `notes`: the copy is it, with what still waits on top.
    pub(crate) fn install(&self, notes: CloudNotes) -> std::io::Result<()> {
        let _held = self.hold();
        let changes = self.queue.changes().unwrap_or_else(|error| {
            eprintln!("nexus-host: could not read the note changes that wait for the app: {error}");
            Vec::new()
        });
        self.show(notes, &changes)
    }

    /// Removes the change the app is done with, if any, and answers the oldest one left.
    fn next(&self, done: Option<nexus_agent_memory::Uuid>) -> std::io::Result<Option<QueuedChange>> {
        let _held = self.hold();
        if let Some(done) = done {
            self.queue.done(done)?;
        }
        Ok(self.queue.changes()?.into_iter().next())
    }
}

/// The repository at `folder`, when its origin is a hosted one: the only kind the person's app can name too.
fn hosted(folder: &std::path::Path) -> Option<Repository> {
    Repository::discover(folder).filter(|repository| repository.key().starts_with("remote:"))
}

/// `host_memory_changes`' arguments.
#[derive(Deserialize)]
struct Taken {
    #[serde(default)]
    done: Option<nexus_agent_memory::Uuid>,
}

impl Server {
    /// This cloud machine's waiting note changes. None on any other host.
    pub(crate) fn memory_queue(&self) -> Option<Arc<MemoryQueue>> {
        self.app_tools()?.relay.as_ref()?.memory_queue()
    }

    /// `host_memory_changes` (`nexus_workbench::provision::MEMORY_CHANGES_CALL`). Only the owner's app takes the changes:
    /// it comes through Gateway's relay, which lets no one else in. A process on the machine, such as an agent that read
    /// the host's token, does not.
    pub(crate) async fn memory_changes(&self, args: Value, peer: Peer) -> Result<Value, String> {
        if peer != Peer::Relayed {
            return Err("Only the owner's Nexus app takes this machine's note changes.".into());
        }
        let relay = self.app_tools().and_then(|tools| tools.relay.clone());
        let (relay, queue) = relay
            .and_then(|relay| relay.memory_queue().map(|queue| (relay, queue)))
            .ok_or("This Nexus host keeps no note changes.")?;
        let taken: Taken = serde_json::from_value(args).map_err(|error| format!("Not a note change: {error}."))?;
        let next = nexus_task::spawn_blocking(move || queue.next(taken.done))
            .await
            .map_err(|error| format!("Reading the note changes stopped: {error}"))?
            .map_err(|error| format!("Could not read the note changes: {error}"))?;
        Ok(json!({ "scope": relay.scope(), "next": next }))
    }
}

#[cfg(test)]
#[path = "memory_queue_tests.rs"]
mod tests;
