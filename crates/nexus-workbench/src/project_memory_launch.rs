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

use nexus_agent_memory::tools::{
    PROJECT_CACHE_ENV, PROJECT_INSTANCE_ENV, PROJECT_NAME_ENV, PROJECT_PAUSED_ENV, PROJECT_PENDING_ENV,
};

/// A project's memory, as a session launched now gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectMemoryLaunch {
    /// Synced: the session reads and queues to this cache file, made as `instance`. While the project's memory is
    /// `off`, a session still gets its tools (they say memory is off), but the Memory page doesn't show the project.
    Ready {
        cache: PathBuf,
        name: String,
        instance: String,
        off: bool,
    },
    /// Switched on, but the first sync has not finished, or (`paused`) a sign-out's cleanup is unfinished: the
    /// session's answers say which.
    Pending { name: String, paused: bool },
}

impl ProjectMemoryLaunch {
    /// The memory tools' environment for it.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Ready {
                cache, name, instance, ..
            } => vec![
                (PROJECT_CACHE_ENV, cache.display().to_string()),
                (PROJECT_NAME_ENV, name.clone()),
                (PROJECT_INSTANCE_ENV, instance.clone()),
            ],
            Self::Pending { name, paused: false } => vec![(PROJECT_PENDING_ENV, name.clone())],
            Self::Pending { name, paused: true } => {
                vec![(PROJECT_PENDING_ENV, name.clone()), (PROJECT_PAUSED_ENV, "1".into())]
            }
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

/// Every synced project whose memory is on, by name and cache file, once each: what the person's Memory page lists.
pub fn ready() -> Vec<(String, PathBuf)> {
    let projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut ready: Vec<(String, PathBuf)> = projects
        .values()
        .filter_map(|state| match state {
            ProjectMemoryLaunch::Ready {
                cache,
                name,
                off: false,
                ..
            } => Some((name.clone(), cache.clone())),
            ProjectMemoryLaunch::Ready { off: true, .. } | ProjectMemoryLaunch::Pending { .. } => None,
        })
        .collect();
    ready.sort();
    ready.dedup_by(|a, b| a.1 == b.1);
    ready
}

/// Whether any project's memory waits for a sign-out's cleanup: the person's Memory page says so.
pub fn paused() -> bool {
    PROJECTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values()
        .any(|state| matches!(state, ProjectMemoryLaunch::Pending { paused: true, .. }))
}

/// By local project ID, as the app last said.
static PROJECTS: LazyLock<Mutex<HashMap<String, ProjectMemoryLaunch>>> = LazyLock::new(Default::default);
/// By session ID, as each session launched.
static SESSIONS: LazyLock<Mutex<HashMap<String, ProjectMemoryLaunch>>> = LazyLock::new(Default::default);

/// Counts the changes [`set_project`] made, so a page that lists [`ready`] knows to read it again.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times a project's memory changed state since the app started.
pub fn changes() -> u64 {
    CHANGES.load(std::sync::atomic::Ordering::Acquire)
}

/// A project's notes may have changed (a synced pass): a page that lists [`ready`] reads them again.
pub fn touch() {
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Where local project `project`'s memory stands now. None: it has no project memory (off, not linked, no access).
pub fn set_project(project: &str, state: Option<ProjectMemoryLaunch>) {
    let mut projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let changed = match state {
        Some(state) => projects.insert(project.to_owned(), state.clone()).as_ref() != Some(&state),
        None => projects.remove(project).is_some(),
    };
    if changed {
        CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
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
            off: false,
        };
        set_project(
            "local-a",
            Some(ProjectMemoryLaunch::Pending {
                name: "Atlas".into(),
                paused: false,
            }),
        );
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

    /// Memory turned off: the Memory page drops the project, and a session launched now still gets its tools.
    #[test]
    fn an_off_project_leaves_the_page_and_keeps_its_session_tools() {
        let state = |off| ProjectMemoryLaunch::Ready {
            cache: PathBuf::from("/off-test.db"),
            name: "Orion".into(),
            instance: "i1".into(),
            off,
        };
        let listed = || ready().contains(&("Orion".to_owned(), PathBuf::from("/off-test.db")));
        set_project("local-off", Some(state(false)));
        assert!(listed());
        let before = changes();
        set_project("local-off", Some(state(true)));
        assert!(changes() > before, "an open page hears it");
        assert!(!listed());
        bind_session("while-off", "local-off");
        assert!(of_session("while-off").and_then(|state| state.memory()).is_some());
        set_project("local-off", None);
    }
}
