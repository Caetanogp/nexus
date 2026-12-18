//! A cloud session's notes on this computer. The machine holds a read-only copy of the person's notes
//! (`host_memory`). Its agent's `remember`, `edit` and `forget` come here as relayed calls (`MEMORY_TOOLS`): this build
//! writes the person's own store, with a local session's checks, sends the machine a fresh copy, then answers. So the
//! agent's next `recall` sees the change.
//!
//! The copy follows this computer's project on the session's repository, as a cloud start's does
//! (`workspace/cloud_memory.rs`): its Memory choice, Shared with no such project, and this repository only when the
//! choice can't be read. Each connect of a cloud machine sends it a fresh copy too, so notes saved here meanwhile
//! reach it. Before that copy, this build takes the changes the machine kept while no app was connected (`queued.rs`).

mod queued;

use std::path::Path;

use nexus_agent_memory::tools::{Session, WRITES};
use nexus_agent_memory::{CloudNotes, Repository, Sharing, Store};
use nexus_desktop_mcp::app_socket::Grant;
use nexus_workbench::event::{Project, ThreadSummary};
use serde_json::{Value, json};

use super::{Machines, ServerTools};

/// What a write answers while shared memory is off on this computer.
pub(super) const MEMORY_OFF: &str = "The note was not saved: shared memory is off on the person's computer. They can turn it on in Desktop Shared memory settings.";
/// What a write answers when this build does not know the session yet (its machine's sessions are still being read).
const UNKNOWN_SESSION: &str =
    "The note was not saved: the person's Nexus app does not know this session yet. Try again in a moment.";

/// The repository of session `thread` among its machine's `projects`: its project's first hosted remote.
pub(super) fn repository_of(projects: &[Project], thread: &ThreadSummary) -> Option<Repository> {
    let project = projects.iter().find(|project| project.id == thread.project_id)?;
    project.remotes.iter().find_map(|remote| Repository::from_url(remote))
}

/// The repository a cloud machine's copy is for: its newest session's, else its first project's with a hosted remote.
pub(super) fn machine_repository<'a>(
    projects: &[Project],
    threads: impl IntoIterator<Item = &'a ThreadSummary>,
) -> Option<Repository> {
    let newest = threads
        .into_iter()
        .filter(|thread| !thread.archived)
        .max_by_key(|thread| thread.updated_at);
    newest.and_then(|thread| repository_of(projects, thread)).or_else(|| {
        projects
            .iter()
            .find_map(|project| project.remotes.iter().find_map(|remote| Repository::from_url(remote)))
    })
}

/// This computer's Memory choice for `repository`: that of the first of `projects` (this computer's) on it, read with
/// `read`. Shared with no such project, as a new project does; this repository only when the choice can't be read.
pub(super) fn sharing_for(
    projects: &[Project],
    repository: Option<&Repository>,
    read: impl Fn(&str) -> Result<Sharing, String>,
) -> Sharing {
    let Some(repository) = repository else {
        return Sharing::Shared;
    };
    let here = projects.iter().find(|project| {
        project
            .remotes
            .iter()
            .any(|remote| Repository::from_url(remote).as_ref() == Some(repository))
    });
    match here.map(|project| read(&project.id)) {
        None => Sharing::Shared,
        Some(Ok(sharing)) => sharing,
        Some(Err(_)) => Sharing::Repository,
    }
}

/// [`sharing_for`] with this computer's projects, from the store in `data`.
fn sharing_here(data: &Path, repository: Option<&Repository>) -> Sharing {
    match crate::local_store::open_in(data) {
        Ok(None) => sharing_for(&[], repository, |_| Ok(Sharing::Shared)),
        Ok(Some(store)) => match store.projects() {
            Ok(projects) => sharing_for(&projects, repository, |id| store.memory_sharing(id)),
            Err(_) => Sharing::Repository,
        },
        Err(_) => Sharing::Repository,
    }
}

/// Cloud session `thread`'s write `name` with `arguments`, by its agent `agent`, on `store`. The same checks as a
/// local session's write.
pub(super) fn write(
    store: Store,
    repository: Option<Repository>,
    sharing: Sharing,
    (agent, thread): (&str, &str),
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    if !WRITES.contains(&name) {
        return Err("Only remember, edit and forget reach the person's app.".into());
    }
    let session =
        Session::for_cloud_write(store, repository, agent.into(), thread.into(), sharing).ok_or(MEMORY_OFF)?;
    session.call(name, arguments)
}

/// The copy a cloud machine on `repository` gets: an empty one, which removes it, while no note goes.
pub(super) fn copy(store: &Store, repository: Option<&Repository>, sharing: Sharing) -> CloudNotes {
    store
        .cloud_notes(repository, sharing)
        .ok()
        .flatten()
        .filter(|copy| !copy.notes.is_empty())
        .unwrap_or_default()
}

/// A tool call's JSON-RPC answer to `message`.
fn answered(message: &Value, result: Result<Value, String>) -> Value {
    let result = match result {
        Ok(value) => nexus_client::mcp::tool_result(&value, false),
        Err(text) => nexus_client::mcp::tool_result(&json!({ "message": text }), true),
    };
    json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })
}

impl Machines {
    /// Cloud machine `machine`'s relayed write `message` of session `grant.thread`, answered once the machine has the
    /// fresh copy. Runs on the answer's own thread.
    pub(super) fn memory_write(&self, tools: &ServerTools, machine: &str, grant: &Grant, message: &Value) -> Value {
        answered(message, self.write_here(tools, machine, grant, message))
    }

    fn write_here(&self, tools: &ServerTools, machine: &str, grant: &Grant, message: &Value) -> Result<Value, String> {
        if !self.is_cloud(machine) {
            return Err("The note was not saved: only a cloud session's notes come through the app.".into());
        }
        let (agent, repository) = self
            .with_server(machine, |server| {
                let thread = server.threads.get(&grant.thread)?;
                Some((
                    thread.agent.as_str().to_string(),
                    repository_of(&server.projects, thread),
                ))
            })
            .flatten()
            .ok_or(UNKNOWN_SESSION)?;
        let sharing = sharing_here(&tools.data, repository.as_ref());
        let store = Store::local().map_err(|error| format!("The note was not saved: {error}"))?;
        let params = &message["params"];
        let name = params["name"].as_str().unwrap_or_default();
        let written = write(
            store.clone(),
            repository.clone(),
            sharing,
            (&agent, &grant.thread),
            name,
            &params["arguments"],
        )?;
        let fresh = copy(&store, repository.as_ref(), sharing);
        if let Err(error) = tools.runtime.block_on(self.send_copy(machine, fresh)) {
            // The note is saved here; the machine's copy catches up at its next connect.
            eprintln!("nexus-desktop-gpui: {machine} did not take the fresh notes: {error}");
        }
        Ok(written)
    }

    async fn send_copy(&self, machine: &str, copy: CloudNotes) -> Result<Value, String> {
        let caller = self.caller(machine)?;
        Ok(caller
            .call(nexus_workbench::provision::MEMORY_CALL, json!(copy))
            .await?)
    }

    /// Cloud machine `machine` connected and its sessions were read: it gets a fresh copy of the notes, so a note
    /// saved here since its last copy reaches it.
    pub(super) async fn refresh_memory(&self, machine: &str) {
        self.take_queued_notes(machine).await;
        let Some(data) = self.server_tools.lock().ok().and_then(|held| held.data()) else {
            return;
        };
        let Some(repository) = self
            .with_server(machine, |server| {
                machine_repository(&server.projects, server.threads.values())
            })
            .flatten()
        else {
            return;
        };
        let fresh = tokio::task::spawn_blocking(move || {
            let sharing = sharing_here(&data, Some(&repository));
            Store::local()
                .map(|store| copy(&store, Some(&repository), sharing))
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        if let Err(error) = self.send_copy(machine, fresh).await {
            eprintln!("nexus-desktop-gpui: {machine} did not take the fresh notes: {error}");
        }
    }
}

#[cfg(test)]
#[path = "cloud_memory_tests.rs"]
mod tests;
