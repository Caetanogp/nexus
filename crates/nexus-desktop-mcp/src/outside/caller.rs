//! Who is on the other end of the socket: a process that one of the app's sessions started, or another of the
//! person's processes.
//!
//! The app starts each session's processes (its agent, the commands of its terminal, its hooks) with the session's id
//! in `NEXUS_SESSION_ID`. Every process those start inherits it. The socket names the connecting process, and
//! [`sessions_of`] reads that variable from the environment that process and each of its ancestors started with. A
//! child that drops the variable still has a parent that carries it.
//!
//! A caller from one of the app's sessions may read, and may message a session as its own session (`as_session`). It
//! may not act as the person: start, stop, or message without `as_session` ([`super::tools::person_acts`]). A session
//! of another app (a test build that an agent runs) does not count, so an agent can still drive that app.

use std::collections::HashSet;

/// The variable that names a process's session.
pub const SESSION_VAR: &str = "NEXUS_SESSION_ID";

/// The most ancestors [`sessions_of`] reads.
const MAX_DEPTH: usize = 256;

/// The process that connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// The socket named the process. `sessions` holds the session ids that it and its ancestors started with, nearest
    /// first. It is empty for a process that no session started.
    Process { sessions: Vec<String> },
    /// The socket could not name the process.
    Unidentified,
}

impl Caller {
    /// A process that no session started.
    pub fn person() -> Caller {
        Caller::Process { sessions: Vec::new() }
    }

    /// The caller with process id `pid`, read from the system. None: the socket could not name it.
    pub fn of_pid(pid: Option<u32>) -> Caller {
        match pid {
            Some(pid) => Caller::Process {
                sessions: sessions_of(pid, nexus_process_tree::parent, |pid| {
                    nexus_process_tree::env_value(pid, SESSION_VAR)
                }),
            },
            None => Caller::Unidentified,
        }
    }

    /// Whether one of the app's sessions started this caller. `is_session` says whether an id names one of the app's
    /// sessions. An unidentified caller counts as one: the socket names every caller on Linux and macOS, so only an
    /// error leads here, and reading stays open.
    pub fn in_session(&self, is_session: impl Fn(&str) -> bool) -> bool {
        match self {
            Caller::Process { sessions } => sessions.iter().any(|id| is_session(id)),
            Caller::Unidentified => true,
        }
    }
}

/// The session ids that `pid` and its ancestors started with, nearest first, each once. `parent` gives a process's
/// parent, and `session` the value of [`SESSION_VAR`] a process started with. The walk ends at a process with no
/// parent, at pid 1, at a loop, or after [`MAX_DEPTH`] processes.
pub fn sessions_of(
    pid: u32,
    parent: impl Fn(u32) -> Option<u32>,
    session: impl Fn(u32) -> Option<String>,
) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut next = Some(pid);
    while let Some(pid) = next {
        if pid == 0 || seen.len() >= MAX_DEPTH || !seen.insert(pid) {
            break;
        }
        if let Some(id) = session(pid).filter(|id| !id.is_empty())
            && !found.contains(&id)
        {
            found.push(id);
        }
        next = if pid == 1 { None } else { parent(pid) };
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A process tree: each pid's parent and its session id.
    struct Tree {
        parents: HashMap<u32, u32>,
        sessions: HashMap<u32, &'static str>,
    }

    impl Tree {
        fn new(parents: &[(u32, u32)], sessions: &[(u32, &'static str)]) -> Tree {
            Tree {
                parents: parents.iter().copied().collect(),
                sessions: sessions.iter().copied().collect(),
            }
        }

        fn sessions_of(&self, pid: u32) -> Vec<String> {
            sessions_of(
                pid,
                |pid| self.parents.get(&pid).copied(),
                |pid| self.sessions.get(&pid).map(|id| id.to_string()),
            )
        }
    }

    /// 1 is init, 10 the app, 20 a session's agent, 30 its shell, and 40 a command that dropped the variable. 50 is
    /// the person's terminal, 60 their command.
    fn tree() -> Tree {
        Tree::new(
            &[(10, 1), (20, 10), (30, 20), (40, 30), (50, 1), (60, 50)],
            &[(20, "t_a"), (30, "t_a")],
        )
    }

    #[test]
    fn a_process_that_a_session_started_carries_its_session_even_without_the_variable() {
        let tree = tree();
        assert_eq!(tree.sessions_of(30), ["t_a"]);
        assert_eq!(tree.sessions_of(40), ["t_a"]);
    }

    #[test]
    fn the_persons_own_processes_and_the_app_carry_no_session() {
        let tree = tree();
        for pid in [60, 50, 10, 1] {
            assert!(tree.sessions_of(pid).is_empty(), "{pid}");
        }
        // A process that is gone has no parent to read.
        assert!(tree.sessions_of(99).is_empty());
    }

    /// A test build of the app that a session's agent runs starts sessions of its own. They nest, nearest first.
    #[test]
    fn nested_sessions_are_listed_nearest_first() {
        let tree = Tree::new(
            &[(10, 1), (20, 10), (30, 20), (40, 30), (50, 40)],
            &[(20, "t_outer"), (30, "t_outer"), (40, "t_outer"), (50, "t_inner")],
        );
        assert_eq!(tree.sessions_of(50), ["t_inner", "t_outer"]);
    }

    #[test]
    fn the_walk_ends_on_a_loop_and_on_a_long_chain() {
        let looped = Tree::new(&[(2, 3), (3, 2)], &[(3, "t_a")]);
        assert_eq!(looped.sessions_of(2), ["t_a"]);
        let parents: Vec<(u32, u32)> = (2..2000).map(|pid| (pid, pid + 1)).collect();
        let long = Tree::new(&parents, &[(1999, "t_far")]);
        assert!(long.sessions_of(2).is_empty());
    }

    #[test]
    fn only_a_session_of_this_app_or_an_unnamed_process_counts() {
        let ours = |id: &str| id == "t_a";
        let caller = |sessions: &[&str]| Caller::Process {
            sessions: sessions.iter().map(|id| id.to_string()).collect(),
        };
        assert!(caller(&["t_a"]).in_session(ours));
        assert!(caller(&["t_other", "t_a"]).in_session(ours));
        assert!(!caller(&["t_other"]).in_session(ours));
        assert!(!Caller::person().in_session(ours));
        assert!(Caller::Unidentified.in_session(ours));
    }

    /// This test process runs under no session of an app that has none.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_process_is_named_from_the_system() {
        let caller = Caller::of_pid(Some(std::process::id()));
        assert!(matches!(caller, Caller::Process { .. }));
        assert!(!caller.in_session(|_| false));
        assert_eq!(Caller::of_pid(None), Caller::Unidentified);
    }
}
