//! The Sessions tab's rules, as plain functions: which sessions it lists, their state, the filters and the sort.

use std::collections::{HashMap, HashSet};

use nexus_resources::breakdown::Usage;
use nexus_workbench::idle_hold::Hold;

use crate::host::SessionRow;

/// The sessions the page lists: each that holds something on this computer (its agent or its processes run, it has a
/// worktree, or a subsession below it does), apart from subsessions, which their parent's row rolls up.
pub fn held(rows: &[SessionRow]) -> impl Iterator<Item = &SessionRow> {
    let ids: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    let children = children(rows);
    rows.iter().filter(move |row| {
        let top = row.parent.as_deref().is_none_or(|parent| !ids.contains(parent));
        let holds = |row: &SessionRow| row.live || row.branch.is_some();
        top && (holds(row) || below_in(&row.id, &children).into_iter().any(holds))
    })
}

/// What the page sees for itself, apart from the host's session list.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    /// The last sample's use by session: every process whose `NEXUS_SESSION_ID` names it (its harness, MCP servers,
    /// commands and builds, a terminal's too).
    pub sampled: &'a HashMap<String, Usage>,
    /// The runner's loaded agents, by session (`idle_holds`): it asks the runtime, not the stored summaries.
    pub holds: &'a HashMap<String, Hold>,
}

/// `rows` with `working` and `live` from every source the page has, so a session that holds something is never
/// missed:
///
/// - The host's `live` comes from the summary's capabilities. A summary read back from the store (after the app
///   restarts, while the service kept its agents) has none, so `live` alone drops sessions that run.
/// - The runner lists each loaded agent with its hold; a busy hold is a turn the status has not caught up with.
/// - The sampler finds each process by the session id in its environment: a harness between turns, MCP servers, a
///   command or build left running, whether the runner knows of it or not.
/// - Background commands survive in the stored summary.
///
/// Each source only adds: one that lags (the sample comes each second, the holds every few) never hides a session
/// another one sees. When every source lets go (its processes ended), the row is no longer live.
pub fn running(rows: &[SessionRow], seen: Seen) -> Vec<SessionRow> {
    let mut rows: Vec<SessionRow> = rows
        .iter()
        .map(|row| {
            let mut row = row.clone();
            let hold = seen.holds.get(&row.id);
            row.working = row.working || matches!(hold, Some(Hold::Working));
            row.live = row.live
                || row.working
                || hold.is_some()
                || row.background > 0
                || seen.sampled.get(&row.id).is_some_and(|usage| usage.procs > 0);
            row
        })
        .collect();
    // A session whose subsession runs is live too: its Stop ends them, and its row rolls up their use.
    let live_below: HashSet<String> = {
        let children = children(&rows);
        rows.iter()
            .filter(|row| !row.live && below_in(&row.id, &children).iter().any(|below| below.live))
            .map(|row| row.id.clone())
            .collect()
    };
    for row in &mut rows {
        row.live |= live_below.contains(&row.id);
    }
    rows
}

/// Each session's children, by parent id.
pub fn children(rows: &[SessionRow]) -> HashMap<&str, Vec<&SessionRow>> {
    let mut children: HashMap<&str, Vec<&SessionRow>> = HashMap::new();
    for row in rows {
        if let Some(parent) = row.parent.as_deref() {
            children.entry(parent).or_default().push(row);
        }
    }
    children
}

/// The sessions below `id` in `children`, each once, at any depth.
pub fn below_in<'a>(id: &str, children: &HashMap<&str, Vec<&'a SessionRow>>) -> Vec<&'a SessionRow> {
    let mut found: Vec<&SessionRow> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::from([id]);
    let mut frontier = vec![id];
    while let Some(at) = frontier.pop() {
        for row in children.get(at).into_iter().flatten() {
            if seen.insert(row.id.as_str()) {
                found.push(row);
                frontier.push(row.id.as_str());
            }
        }
    }
    found
}

/// The sessions below `id`, each once, at any depth.
pub fn below<'a>(id: &str, rows: &'a [SessionRow]) -> Vec<&'a SessionRow> {
    below_in(id, &children(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parent: Option<&str>, live: bool, branch: bool) -> SessionRow {
        SessionRow {
            id: id.into(),
            parent: parent.map(Into::into),
            live,
            branch: branch.then(|| format!("nexus/{id}")),
            ..SessionRow::default()
        }
    }

    #[test]
    fn the_list_holds_top_sessions_with_a_process_or_a_worktree() {
        let rows = vec![
            row("a", None, true, false),
            row("b", None, false, true),
            row("c", None, false, false),
            row("a1", Some("a"), true, true),
            // Its parent is gone from the list: it stands on its own.
            row("o", Some("gone"), true, false),
        ];
        let ids: Vec<&str> = held(&rows).map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "o"]);
    }

    fn procs(n: u32) -> Usage {
        Usage {
            procs: n,
            ..Usage::default()
        }
    }

    fn listed(rows: &[SessionRow]) -> Vec<&str> {
        held(rows).map(|row| row.id.as_str()).collect()
    }

    /// After a restart the host says no session is live: every other source still finds the ones that run.
    #[test]
    fn each_source_finds_a_session_the_host_calls_idle() {
        let mut turn = row("turn", None, false, false);
        turn.working = true;
        let mut background = row("background", None, false, false);
        background.background = 1;
        let rows = vec![
            turn,
            row("harness", None, false, false),
            row("loaded", None, false, false),
            background,
            row("idle", None, false, false),
            row("ended", None, false, false),
        ];
        let sampled = HashMap::from([("harness".to_string(), procs(2)), ("ended".to_string(), procs(0))]);
        let holds = HashMap::from([("loaded".to_string(), Hold::Idle { stops_in_ms: 60_000 })]);
        let rows = running(
            &rows,
            Seen {
                sampled: &sampled,
                holds: &holds,
            },
        );
        assert_eq!(listed(&rows), vec!["turn", "harness", "loaded", "background"]);
    }

    #[test]
    fn a_busy_hold_is_a_turn_the_status_missed() {
        let rows = vec![row("a", None, false, false)];
        let holds = HashMap::from([("a".to_string(), Hold::Working)]);
        let rows = running(
            &rows,
            Seen {
                sampled: &HashMap::new(),
                holds: &holds,
            },
        );
        assert!(rows[0].working && rows[0].live);
    }

    #[test]
    fn a_session_leaves_when_its_processes_end() {
        let rows = vec![row("a", None, false, false)];
        let holds = HashMap::new();
        let up = HashMap::from([("a".to_string(), procs(3))]);
        assert_eq!(
            listed(&running(
                &rows,
                Seen {
                    sampled: &up,
                    holds: &holds
                }
            )),
            vec!["a"]
        );
        let down = HashMap::new();
        assert!(
            listed(&running(
                &rows,
                Seen {
                    sampled: &down,
                    holds: &holds
                }
            ))
            .is_empty()
        );
    }

    /// A parent whose own agent stopped is listed while a subsession below it, at any depth, holds something.
    #[test]
    fn a_running_subsession_keeps_its_parent_listed() {
        let rows = vec![
            row("p", None, false, false),
            row("p1", Some("p"), false, false),
            row("p2", Some("p1"), true, false),
            row("q", None, false, false),
            row("q1", Some("q"), false, false),
        ];
        assert_eq!(listed(&rows), vec!["p"]);
        let seen = running(
            &rows,
            Seen {
                sampled: &HashMap::new(),
                holds: &HashMap::new(),
            },
        );
        let live: Vec<&str> = seen.iter().filter(|row| row.live).map(|row| row.id.as_str()).collect();
        assert_eq!(
            live,
            vec!["p", "p1", "p2"],
            "Stop applies to every row above a running one"
        );
    }

    #[test]
    fn below_walks_every_depth_once() {
        let rows = vec![
            row("a", None, true, false),
            row("a1", Some("a"), true, false),
            row("a2", Some("a1"), true, false),
            row("b", None, true, false),
        ];
        let ids: Vec<&str> = below("a", &rows).iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["a1", "a2"]);
    }
}
