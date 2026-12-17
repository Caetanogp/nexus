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
        stops_in_ms: Some(1),
    };
    assert_eq!(loaded(keeps), "Loaded · keeps 1 command");
    let crew = Hold::Keeps {
        commands: 0,
        crew: true,
        watched: false,
        stops_in_ms: Some(1),
    };
    assert_eq!(loaded(crew), "Loaded · keeps its crew");
    let watched = Hold::Keeps {
        commands: 0,
        crew: false,
        watched: true,
        stops_in_ms: None,
    };
    assert_eq!(loaded(watched), "Loaded · keeps a watched command");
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
    assert_eq!(detail_with(&rows[0], 1), detail(&rows[0], &rows));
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

type Worktrees = HashMap<String, Option<u64>>;

fn sample() -> (Vec<SessionRow>, HashMap<String, Usage>, Worktrees) {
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
    let worktrees = HashMap::from([("stopped".to_string(), Some(5_000)), ("big".to_string(), Some(1_000))]);
    (vec![stopped, small, big], usage, worktrees)
}

fn ids(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.row.id.as_str()).collect()
}

fn all_lines(
    rows: &[SessionRow],
    usage: &HashMap<String, Usage>,
    worktrees: &Worktrees,
    measuring: Measuring,
) -> Vec<Line> {
    lines(&Inputs {
        rows,
        holds: &HashMap::new(),
        usage,
        worktrees,
        disk_listed: true,
        measuring,
    })
}

#[test]
fn the_list_sorts_by_each_column() {
    let (rows, usage, worktrees) = sample();
    let all = all_lines(&rows, &usage, &worktrees, Measuring::Live);
    let sorted = |sort| shown(all.clone(), Filter::All, "", Some(sort));
    assert_eq!(ids(&sorted(Sort::Memory)), vec!["big", "small", "stopped"]);
    assert_eq!(ids(&sorted(Sort::Cpu)), vec!["small", "big", "stopped"]);
    assert_eq!(ids(&sorted(Sort::Worktree)), vec!["stopped", "big", "small"]);
    assert_eq!(ids(&sorted(Sort::LastActive)), vec!["stopped", "small", "big"]);
    assert_eq!(ids(&sorted(Sort::Name)), vec!["big", "small", "stopped"]);
}

#[test]
fn before_the_first_sample_the_list_goes_by_state_then_last_active() {
    let (mut rows, usage, worktrees) = sample();
    let mut archived = row("archived", false, false, true);
    archived.updated_at = 99;
    let mut idle = row("idle", false, true, false);
    idle.updated_at = 5;
    rows.extend([archived, idle]);
    let all = all_lines(&rows, &usage, &worktrees, Measuring::Waiting);
    let sort = sort_in_use(Sort::Memory, Measuring::Waiting);
    assert_eq!(sort, None);
    assert_eq!(
        ids(&shown(all.clone(), Filter::All, "", sort)),
        vec!["big", "small", "idle", "stopped", "archived"]
    );
    // Numbers exist: the picked sort takes over.
    assert_eq!(sort_in_use(Sort::Memory, Measuring::Live), Some(Sort::Memory));
    // This computer can't measure: Memory and CPU fall back to Worktree.
    assert_eq!(sort_in_use(Sort::Memory, Measuring::Failed), Some(Sort::Worktree));
    assert_eq!(sort_in_use(Sort::Cpu, Measuring::Failed), Some(Sort::Worktree));
    assert_eq!(sort_in_use(Sort::Name, Measuring::Failed), Some(Sort::Name));
}

#[test]
fn a_live_row_waits_for_its_numbers_and_a_stopped_row_keeps_its_zero() {
    let (rows, usage, mut worktrees) = sample();
    worktrees.insert("small".into(), None);
    let reading = |measuring| {
        let all = all_lines(&rows, &usage, &worktrees, measuring);
        all.iter()
            .map(|line| (line.row.id.clone(), line.reading))
            .collect::<HashMap<_, _>>()
    };
    let waiting = reading(Measuring::Waiting);
    assert_eq!(waiting["big"], Reading::Waiting);
    assert_eq!(waiting["stopped"], Reading::Known);
    assert_eq!(reading(Measuring::Live)["big"], Reading::Known);
    let failed = reading(Measuring::Failed);
    assert_eq!(failed["big"], Reading::Unknown);
    assert_eq!(failed["stopped"], Reading::Known);
    let all = all_lines(&rows, &usage, &worktrees, Measuring::Live);
    let small = all.iter().find(|line| line.row.id == "small").expect("small");
    assert!(small.worktree_waiting, "its worktree is listed, not yet measured");
    let big = all.iter().find(|line| line.row.id == "big").expect("big");
    assert_eq!((big.worktree, big.worktree_waiting), (Some(1_000), false));
}

#[test]
fn a_worktree_waits_until_the_disk_list_says_otherwise() {
    let rows = vec![row("w", false, true, false), {
        let mut bare = row("bare", false, true, false);
        bare.branch = None;
        bare
    }];
    let line = |disk_listed: bool, id: &str| {
        lines(&Inputs {
            rows: &rows,
            holds: &HashMap::new(),
            usage: &HashMap::new(),
            worktrees: &HashMap::new(),
            disk_listed,
            measuring: Measuring::Live,
        })
        .into_iter()
        .find(|line| line.row.id == id)
        .expect("listed")
    };
    assert!(line(false, "w").worktree_waiting);
    assert!(!line(false, "bare").worktree_waiting, "no worktree reads –");
    assert!(!line(true, "w").worktree_waiting, "listed without it: none");
}

#[test]
fn filters_and_find_narrow_the_list() {
    let (rows, usage, worktrees) = sample();
    let all = all_lines(&rows, &usage, &worktrees, Measuring::Live);
    let memory = Some(Sort::Memory);
    assert_eq!(counts(&all), [3, 1, 1, 1]);
    assert_eq!(ids(&shown(all.clone(), Filter::Working, "", memory)), vec!["big"]);
    assert_eq!(ids(&shown(all.clone(), Filter::Loaded, "", memory)), vec!["small"]);
    assert_eq!(ids(&shown(all.clone(), Filter::Stopped, "", memory)), vec!["stopped"]);
    assert_eq!(ids(&shown(all.clone(), Filter::All, "overview", memory)), vec!["big"]);
    assert_eq!(
        ids(&shown(all.clone(), Filter::All, "NEXUS/SMA", memory)),
        vec!["small"]
    );
    assert!(shown(all, Filter::Working, "small", memory).is_empty());
}

#[test]
fn the_figures_count_agents_and_memory() {
    let (rows, usage, worktrees) = sample();
    let all = all_lines(&rows, &usage, &worktrees, Measuring::Live);
    let figures = figures(&rows, &all, 32_000, Some(38.), 16);
    assert_eq!((figures.working, figures.loaded), (1, 2));
    assert_eq!(figures.memory_mb, 2400);
    assert_eq!(percent(figures.memory_share()), "8%");
    assert_eq!(percent(-1.), "0%");
}

#[test]
fn the_cpu_figure_is_the_sum_of_the_rows() {
    let (rows, mut used, worktrees) = sample();
    used.insert("big".into(), usage(2000, 320.));
    used.insert("small".into(), usage(400, 80.));
    let all = all_lines(&rows, &used, &worktrees, Measuring::Live);
    // 400% of one core is 25% of 16.
    let shown = figures(&rows, &all, 32_000, Some(50.), 16);
    assert_eq!(shown.cpu, Some(25.));
    assert_eq!(shown.cpu_caption(), "of 16 cores · computer 50%");
    assert_eq!(shown.cpu_meter(), [0.25, 0.25]);
    // The two are read a moment apart: the rest never goes below zero.
    assert_eq!(figures(&rows, &all, 32_000, Some(24.), 16).cpu_meter(), [0.25, 0.]);
    let before = figures(&rows, &all, 0, None, 0);
    assert_eq!((before.cpu, before.cpu_caption()), (None, String::new()));
}
