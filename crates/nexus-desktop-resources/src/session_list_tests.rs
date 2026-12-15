use std::collections::HashMap;

use nexus_resources::breakdown::Usage;
use nexus_workbench::idle_hold::Hold;

use super::*;
use crate::host::SessionRow;

fn row(id: &str, working: bool, live: bool, archived: bool) -> SessionRow {
    SessionRow {
        id: id.into(),
        title: format!("Session {id}"),
        project: "Nexus".into(),
        branch: Some(format!("nexus/{id}")),
        working,
        live: live || working,
        archived,
        ..SessionRow::default()
    }
}

fn usage(rss_mb: u32, cpu: f32) -> Usage {
    Usage {
        procs: 1,
        cpu,
        rss_mb,
        ..Usage::default()
    }
}

#[test]
fn a_loaded_row_says_why_it_stays() {
    let loaded = |hold| State::Loaded(Some(hold)).label();
    assert_eq!(State::Working.label(), "Working");
    assert_eq!(State::Loaded(None).label(), "Loaded");
    assert_eq!(loaded(Hold::Waking), "Loaded · waits for a wake-up");
    let keeps = Hold::Keeps {
        commands: 1,
        crew: false,
        watched: false,
        stops_in_ms: 1,
    };
    assert_eq!(loaded(keeps), "Loaded · keeps 1 command");
    let crew = Hold::Keeps {
        commands: 0,
        crew: true,
        watched: false,
        stops_in_ms: 1,
    };
    assert_eq!(loaded(crew), "Loaded · keeps its crew");
    assert_eq!(
        loaded(Hold::Idle {
            stops_in_ms: 18 * 60_000 - 5
        }),
        "Loaded · stops in 18 min"
    );
    assert_eq!(loaded(Hold::Idle { stops_in_ms: 0 }), "Loaded · stops now");
    assert_eq!(stops_in(5 * 3_600_000), "stops in 5 h");
    assert_eq!(State::Stopped.label(), "Stopped");
    assert_eq!(State::Archived.label(), "Archived");
}

#[test]
fn the_state_comes_from_the_row_and_its_hold() {
    let holds = HashMap::from([("b".to_string(), Hold::Waking)]);
    assert_eq!(State::of(&row("a", true, true, false), &holds), State::Working);
    assert_eq!(
        State::of(&row("b", false, true, false), &holds),
        State::Loaded(Some(Hold::Waking))
    );
    assert_eq!(State::of(&row("c", false, false, false), &holds), State::Stopped);
    assert_eq!(State::of(&row("d", false, false, true), &holds), State::Archived);
}

#[test]
fn the_detail_names_project_branch_and_what_runs_below() {
    let mut child = row("a1", true, true, false);
    child.parent = Some("a".into());
    child.branch = None;
    let mut background = row("b", false, true, false);
    background.background = 1;
    let archived = row("c", false, false, true);
    let rows = vec![row("a", true, true, false), child, background.clone(), archived.clone()];
    assert_eq!(detail(&rows[0], &rows), "Nexus · nexus/a · 1 subsession");
    assert_eq!(detail(&background, &rows), "Nexus · nexus/b · 1 background command");
    assert_eq!(detail(&archived, &rows), "Nexus · nexus/c · archived");
}

#[test]
fn stop_says_what_ends_and_what_it_frees() {
    assert_eq!(stop_words(0, 0, 0), "Ends the agent. It resumes on your next message.");
    assert_eq!(
        stop_words(2, 1, 1640),
        "Ends the agent, 2 subsessions and 1 background command. Frees 1.6 GB. It resumes on your next message."
    );
    assert_eq!(
        stop_words(0, 3, 0),
        "Ends the agent and 3 background commands. It resumes on your next message."
    );
}

fn sample() -> (Vec<SessionRow>, HashMap<String, Usage>, HashMap<String, u64>) {
    let mut stopped = row("stopped", false, false, false);
    stopped.updated_at = 30;
    let mut small = row("small", false, true, false);
    small.updated_at = 20;
    let mut big = row("big", true, true, false);
    big.updated_at = 10;
    big.title = "Overview dock".into();
    let usage = HashMap::from([
        ("big".to_string(), usage(2000, 14.)),
        ("small".to_string(), usage(400, 30.)),
        // A stopped row's old numbers do not count.
        ("stopped".to_string(), usage(900, 1.)),
    ]);
    let worktrees = HashMap::from([("stopped".to_string(), 5_000), ("big".to_string(), 1_000)]);
    (vec![stopped, small, big], usage, worktrees)
}

fn ids(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.row.id.as_str()).collect()
}

#[test]
fn the_list_sorts_by_each_column() {
    let (rows, usage, worktrees) = sample();
    let holds = HashMap::new();
    let all = lines(&Inputs {
        rows: &rows,
        holds: &holds,
        usage: &usage,
        worktrees: &worktrees,
    });
    let sorted = |sort| shown(all.clone(), Filter::All, "", sort);
    assert_eq!(ids(&sorted(Sort::Memory)), vec!["big", "small", "stopped"]);
    assert_eq!(ids(&sorted(Sort::Cpu)), vec!["small", "big", "stopped"]);
    assert_eq!(ids(&sorted(Sort::Worktree)), vec!["stopped", "big", "small"]);
    assert_eq!(ids(&sorted(Sort::LastActive)), vec!["stopped", "small", "big"]);
    assert_eq!(ids(&sorted(Sort::Name)), vec!["big", "small", "stopped"]);
}

#[test]
fn filters_and_find_narrow_the_list() {
    let (rows, usage, worktrees) = sample();
    let holds = HashMap::new();
    let all = lines(&Inputs {
        rows: &rows,
        holds: &holds,
        usage: &usage,
        worktrees: &worktrees,
    });
    assert_eq!(counts(&all), [3, 1, 1, 1]);
    assert_eq!(ids(&shown(all.clone(), Filter::Working, "", Sort::Memory)), vec!["big"]);
    assert_eq!(
        ids(&shown(all.clone(), Filter::Loaded, "", Sort::Memory)),
        vec!["small"]
    );
    assert_eq!(
        ids(&shown(all.clone(), Filter::Stopped, "", Sort::Memory)),
        vec!["stopped"]
    );
    assert_eq!(
        ids(&shown(all.clone(), Filter::All, "overview", Sort::Memory)),
        vec!["big"]
    );
    assert_eq!(
        ids(&shown(all.clone(), Filter::All, "NEXUS/SMA", Sort::Memory)),
        vec!["small"]
    );
    assert!(shown(all, Filter::Working, "small", Sort::Memory).is_empty());
}

#[test]
fn the_figures_count_agents_and_memory() {
    let (rows, usage, worktrees) = sample();
    let holds = HashMap::new();
    let all = lines(&Inputs {
        rows: &rows,
        holds: &holds,
        usage: &usage,
        worktrees: &worktrees,
    });
    let figures = figures(&rows, &all, 32_000, Some(38.), 16);
    assert_eq!((figures.working, figures.loaded), (1, 2));
    assert_eq!(figures.memory_mb, 2400);
    assert_eq!(percent(figures.memory_share()), "8%");
    assert_eq!(percent(-1.), "0%");
}
