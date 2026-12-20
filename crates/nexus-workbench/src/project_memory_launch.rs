//! Which synced project's memory a session's tools reach, fixed when the session launches.
//!
//! The person's app says, per local project, where its project memory stands ([`set_project`]): ready, with the
//! cache file and its instance, or switched on but not synced yet. A launch copies that for its session
//! ([`bind_session`]), and every place that starts the session's memory tools reads it back ([`of_session`]) and
//! passes it in their environment ([`ProjectMemoryLaunch::env`]). A session keeps what it launched with: a project
//! synced later reaches the next session, and a session never moves to another cache.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use nexus_agent_memory::tools::{PROJECT_CACHE_ENV, PROJECT_INSTANCE_ENV, PROJECT_NAME_ENV, PROJECT_PENDING_ENV};

/// A project's memory, as a session launched now gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectMemoryLaunch {
    /// Synced: the session reads and queues to this cache file, made as `instance`.
    Ready {
        cache: PathBuf,
        name: String,
        instance: String,
    },
    /// Switched on, but the first sync has not finished: the session's answers say so.
    Pending { name: String },
}

impl ProjectMemoryLaunch {
    /// The memory tools' environment for it.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Ready { cache, name, instance } => vec![
                (PROJECT_CACHE_ENV, cache.display().to_string()),
                (PROJECT_NAME_ENV, name.clone()),
                (PROJECT_INSTANCE_ENV, instance.clone()),
            ],
            Self::Pending { name } => vec![(PROJECT_PENDING_ENV, name.clone())],
        }
    }

    /// The memory tools' view of it, for tools that run in this process (a local ACP run's).
    pub fn memory(&self) -> Option<nexus_agent_memory::tools::ProjectMemory> {
        let env = self.env();
        nexus_agent_memory::tools::ProjectMemory::from_env(&|name| {
            env.iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| value.clone())
        })
    }
}

/// Local project `project`'s memory as a session launched now gets it.
pub fn current(project: &str) -> Option<ProjectMemoryLaunch> {
    PROJECTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(project)
        .cloned()
}

/// By local project ID, as the app last said.
static PROJECTS: LazyLock<Mutex<HashMap<String, ProjectMemoryLaunch>>> = LazyLock::new(Default::default);
/// By session ID, as each session launched.
static SESSIONS: LazyLock<Mutex<HashMap<String, ProjectMemoryLaunch>>> = LazyLock::new(Default::default);

/// Where local project `project`'s memory stands now. None: it has no project memory (off, not linked, no access).
pub fn set_project(project: &str, state: Option<ProjectMemoryLaunch>) {
    let mut projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match state {
        Some(state) => projects.insert(project.to_owned(), state),
        None => projects.remove(project),
    };
}

/// Session `session` launches in local project `project`: it keeps the project's memory as it stands now.
pub fn bind_session(session: &str, project: &str) {
    let state = current(project);
    let mut sessions = SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match state {
        Some(state) => sessions.insert(session.to_owned(), state),
        None => sessions.remove(session),
    };
}

/// The project memory session `session` launched with.
pub fn of_session(session: &str) -> Option<ProjectMemoryLaunch> {
    SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(session)
        .cloned()
}

/// Add the project memory session `session` launched with to an agent process's environment, for the memory
/// tools it starts.
pub fn extend_env(session: &str, env: &mut impl Extend<(String, String)>) {
    if let Some(project) = of_session(session) {
        env.extend(project.env().into_iter().map(|(name, value)| (name.to_owned(), value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_keeps_the_project_memory_it_launched_with() {
        let ready = ProjectMemoryLaunch::Ready {
            cache: PathBuf::from("/cache.db"),
            name: "Atlas".into(),
            instance: "i1".into(),
        };
        set_project("local-a", Some(ProjectMemoryLaunch::Pending { name: "Atlas".into() }));
        bind_session("early", "local-a");
        set_project("local-a", Some(ready.clone()));
        bind_session("later", "local-a");
        set_project("local-a", None);
        bind_session("after-off", "local-a");

        assert_eq!(
            of_session("early").map(|state| state.env()),
            Some(vec![(PROJECT_PENDING_ENV, "Atlas".to_owned())])
        );
        assert_eq!(of_session("later"), Some(ready));
        assert_eq!(of_session("after-off"), None);
    }
}
