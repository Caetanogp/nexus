//! Cloud children in their parent's tree. A local session's agent can start a child on a cloud machine
//! (`nexus_workbench::linked::cloud`). This computer keeps one row per such child: its Gateway session id (`cs_…`) and
//! its parent. The child's machine answers as any cloud machine, so its sessions arrive as a cloud project of their own.
//!
//! [`adopt`] files them under the parent instead: each session of the child's machine joins the parent's project as a
//! linked session of the parent, and keeps its machine. Before its machine was read (it sleeps, or it is not made yet),
//! the child shows as a stand-in row with the title it was started with. A machine project left empty goes away.
//!
//! [`nest`] files the tree Gateway itself describes: each session of `GET /v1/sessions` names its own thread and the
//! session that started it, so a child read on another device nests under its parent here, with no row of this
//! computer's own.

use std::collections::{HashMap, HashSet};

use nexus_client::sessions::Session;
use nexus_workbench::event::ThreadSummary;
use nexus_workbench::linked::cloud::CloudChild;
use serde_json::json;

use super::{CodeProject, CodeSession};
use crate::machines::CloudView;

/// Files each of `children` under its parent in `projects` (see the module). A child whose parent is not listed here
/// (archived, deleted, or another organization's) stays where it is.
pub fn adopt(projects: &mut Vec<CodeProject>, children: &[CloudChild], machines: &[CloudView]) {
    let local_parent = |projects: &[CodeProject], id: &str| {
        projects
            .iter()
            .position(|project| project.machine.is_none() && project.sessions.iter().any(|session| session.id == id))
    };
    let mut adopted: Vec<(&CloudChild, Vec<CodeSession>)> = Vec::new();
    for child in children {
        if local_parent(projects, &child.parent_id).is_none() {
            continue;
        }
        let machine = machines
            .iter()
            .find(|machine| machine.info.session_id.as_deref() == Some(child.id.as_str()))
            .map(|machine| machine.id.clone());
        let mut moved = machine
            .as_deref()
            .map(|machine| take_machine_sessions(projects, machine))
            .unwrap_or_default();
        if moved.is_empty() {
            moved.extend(stand_in(child, machine));
        }
        adopted.push((child, moved));
    }
    for (child, sessions) in adopted {
        let Some(home) = local_parent(projects, &child.parent_id) else {
            continue;
        };
        let project_id = projects[home].id.clone();
        let ids: Vec<String> = sessions.iter().map(|session| session.id.clone()).collect();
        for mut session in sessions {
            if session.parent.as_ref().is_none_or(|parent| !ids.contains(parent)) {
                session.parent = Some(child.parent_id.clone());
            }
            session.project_id = project_id.clone();
            projects[home].sessions.push(session);
        }
    }
}

/// Every session of `machine`'s projects, taken out of them; the emptied projects go.
fn take_machine_sessions(projects: &mut Vec<CodeProject>, machine: &str) -> Vec<CodeSession> {
    let mut taken = Vec::new();
    for project in projects
        .iter_mut()
        .filter(|project| project.machine.as_deref() == Some(machine))
    {
        for mut session in project.sessions.drain(..) {
            session.machine = Some(machine.to_string());
            taken.push(session);
        }
    }
    projects.retain(|project| project.machine.as_deref() != Some(machine) || !project.sessions.is_empty());
    taken
}

/// How often the sidebar reads Gateway's sessions. Between reads it files the tree with the rows it kept.
pub const READ_EVERY: std::time::Duration = std::time::Duration::from_secs(15);
/// How long the sidebar waits for Gateway's sessions. A slower answer keeps the rows it has.
pub const READ_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// Gateway's sessions as the sidebar last read them, and when it may read them again ([`nest`] files them).
#[derive(Default)]
pub struct GatewayTree {
    scope: Option<String>,
    rows: Vec<Session>,
    next: Option<std::time::Instant>,
    /// The sessions ended here, under each id they had. A read that began before the end can still list one.
    ended: HashSet<String>,
}

impl GatewayTree {
    /// The tree of `scope` (`<gateway>|<org>`), the Code store's own scope. Another scope keeps no rows and reads at
    /// once: its read window would keep the old organization's rows, which file into the new one's projects.
    pub fn for_scope(&mut self, scope: &str) {
        if self.scope.as_deref() == Some(scope) {
            return;
        }
        self.scope = Some(scope.to_string());
        self.rows.clear();
        self.next = None;
    }

    /// Whether a read is due at `now`. A due read sets the next one [`READ_EVERY`] later.
    pub fn due(&mut self, now: std::time::Instant) -> bool {
        if self.next.is_some_and(|at| at > now) {
            return false;
        }
        self.next = Some(now + READ_EVERY);
        true
    }

    /// Keeps the rows of a read that answered. `None` (no read, failed, late) keeps the rows it has.
    pub fn answered(&mut self, rows: Option<Vec<Session>>) {
        if let Some(rows) = rows {
            self.rows = rows;
            self.drop_ended();
        }
    }

    /// The sessions `ids` ended here, with their machine: no read shows them again.
    pub fn ended(&mut self, ids: impl IntoIterator<Item = String>) {
        self.ended.extend(ids);
        self.drop_ended();
    }

    fn drop_ended(&mut self) {
        let ended = &self.ended;
        let is_ended = |id: &str| ended.contains(id);
        self.rows
            .retain(|row| !is_ended(&row.id) && !row.thread_id.as_deref().is_some_and(is_ended));
    }

    /// Files `projects` with the rows it holds, less the sessions ended here.
    pub fn nest(&self, projects: &mut Vec<CodeProject>) {
        if !self.ended.is_empty() {
            projects.retain_mut(|project| {
                let before = project.sessions.len();
                project.sessions.retain(|session| !self.ended.contains(&session.id));
                // A cloud project is there for its sessions only.
                project.machine.is_none() || !project.sessions.is_empty() || before == 0
            });
        }
        nest(projects, &self.rows);
    }

    /// The rows it kept from the last read that answered.
    pub fn rows(&self) -> &[Session] {
        &self.rows
    }
}

/// Files each session of `rows` under the thread of the session that started it (see the module). A thread this
/// computer lists in no project stands in its parent's project, on the row's own machine, until its machine is read.
/// A session whose parent is not listed here stays where it is, and `adopt` files the children of a local parent.
/// `adopt`'s stand-in for an unread machine is keyed by the session's id, so a row under either id is the session's.
pub fn nest(projects: &mut Vec<CodeProject>, rows: &[Session]) {
    let mut threads: HashMap<&str, &str> = HashMap::new();
    for row in rows {
        if let Some(thread) = row.thread_id.as_deref() {
            threads.insert(row.id.as_str(), thread);
        }
    }
    let mut links: Vec<(usize, &Session, &str, &str)> = rows
        .iter()
        .filter_map(|row| {
            let parent = row.parent_session_id.as_deref()?;
            let thread = *threads.get(row.id.as_str())?;
            let at = *threads.get(parent)?;
            (thread != at).then_some((depth(rows, row), row, thread, at))
        })
        .collect();
    // Gateway lists the newest session first, so a grandchild comes before its parent: file the shallowest first, or a
    // row moved after its child stays behind in the project its machine was read as.
    links.sort_by_key(|(depth, ..)| *depth);
    let mut moved = false;
    for (_, row, thread, parent) in links {
        let Some((home, _)) = place(projects, parent) else {
            continue;
        };
        let listed = place(projects, thread).or_else(|| place(projects, row.id.as_str()));
        if let Some((project, at)) = listed.filter(|(project, _)| *project == home) {
            // A link the workbench wrote to a thread this project lists outranks the tree Gateway describes.
            let kept = projects[project].sessions[at]
                .parent
                .as_deref()
                .is_some_and(|parent| matches!(place(projects, parent), Some((at, _)) if at == project));
            if !kept {
                projects[project].sessions[at].parent = Some(parent.to_string());
            }
            continue;
        }
        let project_id = projects[home].id.clone();
        let mut session = match listed {
            Some((project, at)) => {
                moved |= projects[project].machine.is_some();
                projects[project].sessions.remove(at)
            }
            None => match nest_stand_in(row, thread) {
                Some(session) => session,
                None => continue,
            },
        };
        session.parent = Some(parent.to_string());
        session.project_id = project_id;
        projects[home].sessions.push(session);
    }
    if moved {
        projects.retain(|project| project.machine.is_none() || !project.sessions.is_empty());
    }
}

/// How many parents `row` has in `rows`, counted up its chain: Gateway's own `depth` may be absent. A loop stops at
/// the number of rows.
fn depth(rows: &[Session], row: &Session) -> usize {
    let mut depth = 0;
    let mut at = row;
    while let Some(parent) = at.parent_session_id.as_deref() {
        match rows.iter().find(|row| row.id == parent) {
            Some(next) if depth < rows.len() => {
                depth += 1;
                at = next;
            }
            _ => break,
        }
    }
    depth
}

/// Where the row of thread `thread` is: its project's index and its own.
fn place(projects: &[CodeProject], thread: &str) -> Option<(usize, usize)> {
    projects.iter().enumerate().find_map(|(index, project)| {
        project
            .sessions
            .iter()
            .position(|session| session.id == thread)
            .map(|at| (index, at))
    })
}

/// The row of a thread this computer lists in no project: its session's title and agent, at rest, on its machine. A
/// session with no cloud machine runs on another computer, and a row with no machine would read as this computer's.
fn nest_stand_in(row: &Session, thread: &str) -> Option<CodeSession> {
    let machine = row.machine_id()?.to_string();
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": thread, "projectId": "", "title": row.title.clone().unwrap_or_default(),
        "agent": row.agent.as_deref().unwrap_or("claude"), "model": row.model,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
        "parentThreadId": null,
    }))
    .ok()?;
    let mut session = CodeSession::of(summary);
    session.machine = Some(machine);
    Some(session)
}

/// The row of a child whose machine was not read: its title and agent as it was started, at rest, on `machine`.
fn stand_in(child: &CloudChild, machine: Option<String>) -> Option<CodeSession> {
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": child.id, "projectId": "", "title": child.title, "agent": child.agent.as_str(), "model": child.model,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": child.created_at, "updatedAt": child.created_at,
        "archived": false, "parentThreadId": child.parent_id,
    }))
    .ok()?;
    let mut session = CodeSession::of(summary);
    session.machine = machine;
    Some(session)
}

#[cfg(any(test, feature = "test-support"))]
// Test code. With `test-support` and no `test`, the app's tests use some helpers here and the crate's own tests the rest.
#[cfg_attr(not(test), allow(dead_code, unused_imports, clippy::disallowed_methods))]
#[path = "cloud_children_tests.rs"]
pub mod tests;
