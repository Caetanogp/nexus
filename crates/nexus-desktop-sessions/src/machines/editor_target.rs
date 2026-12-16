//! Where "Open in editor" opens a server's session: its SSH destination and the session's folder there. An editor
//! that opens folders over SSH (`nexus_workbench::editors::remote_args`) connects with the person's own SSH setup, as
//! the app's own connection to the server does.
//!
//! A cloud machine has no such address. The app reaches it with a key and a known-hosts file of its own, with no SSH
//! config (`nexus_remote::ssh::Target::Direct`), at an address that changes each time the machine wakes. An editor
//! could reach it only through an entry the app would write in the person's `~/.ssh/config` and keep up to date, so a
//! cloud session's folder does not open in an editor.

use nexus_workbench::event::{Project, ThreadSummary};

use super::{Machines, Reach};

/// What "Open in editor" answers for a cloud session.
const CLOUD_EDITOR: &str =
    "A cloud machine's folder does not open in an editor. Its address changes each time it wakes.";

/// The folder of `thread` on its machine: its worktree's, else its project's.
pub fn folder_of(thread: &ThreadSummary, project: Option<&Project>) -> Option<String> {
    thread
        .worktree
        .as_ref()
        .map(|worktree| worktree.path.clone())
        .or_else(|| project.map(|project| project.path.clone()))
        .filter(|folder| !folder.is_empty())
}

impl Machines {
    /// Server `machine`'s SSH destination and the folder of session `thread` there, for an editor that opens folders
    /// over SSH. A cloud machine's session has none ([`CLOUD_EDITOR`]).
    pub fn editor_target(&self, machine: &str, thread: &str) -> Result<(String, String), String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "The machines' state is not readable.".to_string())?;
        let server = state
            .servers
            .iter()
            .find(|server| server.setting.id == machine)
            .ok_or("No such machine.")?;
        if matches!(server.reach, Reach::Cloud) {
            return Err(CLOUD_EDITOR.into());
        }
        let summary = server
            .threads
            .get(thread)
            .ok_or("The session is not read from its server yet.")?;
        let project = server.projects.iter().find(|project| project.id == summary.project_id);
        let folder = folder_of(summary, project).ok_or("The server did not say where the session's folder is.")?;
        Ok((server.setting.ssh.trim().to_string(), folder))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn thread(worktree: Option<&str>) -> ThreadSummary {
        let mut thread: ThreadSummary = serde_json::from_value(json!({
            "id": "t1", "projectId": "p1", "title": "Server session",
            "agent": "claude", "model": null, "permissionMode": "default", "via": "nexus",
            "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false
        }))
        .expect("thread summary wire shape");
        thread.worktree = worktree.map(|path| {
            serde_json::from_value(json!({ "path": path, "branch": "feat", "base": "origin/main" }))
                .expect("worktree wire shape")
        });
        thread
    }

    fn project() -> Project {
        serde_json::from_value(json!({
            "id": "p1", "name": "app", "path": "/srv/app", "branch": "main", "remotes": [], "addedAt": 1
        }))
        .expect("project wire shape")
    }

    #[test]
    fn a_server_session_opens_its_worktree_else_its_projects_folder() {
        assert_eq!(
            folder_of(&thread(Some("/srv/wt/feat")), Some(&project())).as_deref(),
            Some("/srv/wt/feat")
        );
        assert_eq!(folder_of(&thread(None), Some(&project())).as_deref(), Some("/srv/app"));
        assert_eq!(folder_of(&thread(None), None), None, "no project read yet");
    }
}
