use super::*;

const APP: u32 = 100;

fn process(pid: u32, ppid: u32, role: Role, name: &str, args: &[&str], session: Option<&str>, rss: u32) -> ProcSample {
    ProcSample {
        pid,
        ppid,
        role,
        session: session.map(str::to_string),
        name: name.to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        cpu: 0.0,
        rss_mb: rss,
        read_mb_s: 0.0,
        write_mb_s: 0.0,
        age_s: 60,
    }
}

fn busy(mut process: ProcSample, cpu: f32) -> ProcSample {
    process.cpu = cpu;
    process
}

/// Session t_a: Claude Code with Nexus's two MCP helpers and Playwright's, a dev server it runs in a shell, a cargo
/// build, and a command the Terminal tab ran. Its subsession t_c runs Codex; t_c's own subsession t_d runs a shell.
fn desktop() -> Vec<ProcSample> {
    let a = Some("t_a");
    vec![
        process(APP, 1, Role::App, "nexus-desktop-gpui", &[], None, 300),
        process(200, APP, Role::Harness, "claude", &[], a, 620),
        process(201, 200, Role::NexusMcp, "nexus-desktop-gpui", &["--mcp"], a, 38),
        process(
            202,
            200,
            Role::NexusMcp,
            "nexus-desktop-gpui",
            &["--browser-mcp"],
            a,
            26,
        ),
        process(
            203,
            200,
            Role::Tool,
            "node playwright-mcp",
            &["/x/playwright-mcp.js"],
            a,
            100,
        ),
        process(204, 203, Role::Tool, "chrome", &["--headless"], a, 64),
        process(
            210,
            200,
            Role::Tool,
            "zsh",
            &[
                "-c",
                "-l",
                "source /tmp/snap.sh && eval 'pnpm dev' < /dev/null && pwd -P >| /tmp/cwd",
            ],
            a,
            4,
        ),
        process(211, 210, Role::Tool, "node pnpm", &["/x/pnpm.cjs", "dev"], a, 208),
        busy(
            process(
                220,
                200,
                Role::Tool,
                "zsh",
                &["-c", "cargo nextest run -p nexus-desktop"],
                a,
                4,
            ),
            1.0,
        ),
        busy(
            process(221, 220, Role::Build, "cargo", &["nextest", "run"], a, 40),
            10.0,
        ),
        busy(
            process(222, 221, Role::Build, "rustc", &["--crate-name", "a"], a, 30),
            100.0,
        ),
        busy(
            process(223, 221, Role::Build, "rustc", &["--crate-name", "b"], a, 30),
            100.0,
        ),
        busy(process(224, 221, Role::Build, "ld", &[], a, 20), 50.0),
        process(230, APP, Role::Tool, "zsh", &["-lc", "git status"], a, 6),
        process(231, 230, Role::Tool, "git", &["status"], a, 10),
        process(300, APP, Role::Harness, "codex", &[], Some("t_c"), 206),
        process(301, 300, Role::Tool, "zsh", &["-c", "ls"], Some("t_c"), 54),
        process(400, APP, Role::Harness, "claude", &[], Some("t_d"), 26),
        process(500, APP, Role::Harness, "claude", &[], Some("t_b"), 400),
    ]
}

fn parents() -> HashMap<String, String> {
    HashMap::from([
        ("t_c".to_string(), "t_a".to_string()),
        ("t_d".to_string(), "t_c".to_string()),
    ])
}

fn group(breakdown: &Breakdown, part: Part) -> &Group {
    breakdown
        .groups
        .iter()
        .find(|group| group.part == part)
        .unwrap_or_else(|| panic!("no {part:?} group"))
}

#[test]
fn a_session_splits_into_harness_servers_subsessions_commands_and_builds() {
    let breakdown = Breakdown::of("t_a", &desktop(), &parents());
    let parts: Vec<Part> = breakdown.groups.iter().map(|group| group.part).collect();
    assert_eq!(parts, Part::ALL.to_vec());

    let harness = group(&breakdown, Part::Harness);
    assert_eq!(harness.usage.rss_mb, 620);
    assert_eq!(harness.items[0].label, "claude");

    // Nexus's two helpers are tagged; Playwright's server holds its browser.
    let mcp = group(&breakdown, Part::Mcp);
    assert_eq!(mcp.items.len(), 3);
    assert_eq!(mcp.items.iter().filter(|item| item.nexus).count(), 2);
    let playwright = mcp.items.iter().find(|item| item.pid == 203).expect("playwright");
    assert_eq!(playwright.usage.rss_mb, 164);
    assert_eq!(playwright.usage.procs, 2);

    // The dev server, unwrapped from Claude Code's shell, and the Terminal tab's command.
    let commands = group(&breakdown, Part::Commands);
    let labels: Vec<&str> = commands.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, ["pnpm dev", "git status"]);
    assert_eq!(commands.items[0].usage.rss_mb, 212);

    let builds = group(&breakdown, Part::Builds);
    assert_eq!(builds.items.len(), 1);
    let build = &builds.items[0];
    assert_eq!(build.label, "cargo nextest run -p nexus-desktop");
    assert_eq!(
        build.programs,
        vec![("rustc".to_string(), 2), ("cargo".into(), 1), ("ld".into(), 1)]
    );
    assert_eq!(build.usage.cpu, 261.0);
}

#[test]
fn subsessions_roll_up_into_one_item_per_direct_child() {
    let breakdown = Breakdown::of("t_a", &desktop(), &parents());
    let subsessions = group(&breakdown, Part::Subsessions);
    assert_eq!(subsessions.items.len(), 1);
    let child = &subsessions.items[0];
    assert_eq!(child.session.as_deref(), Some("t_c"));
    // t_c's Codex and shell, and t_d below it.
    assert_eq!(child.usage.rss_mb, 206 + 54 + 26);
    assert_eq!(child.pid, 300);
    // The other top session is nobody's.
    assert!(
        breakdown
            .groups
            .iter()
            .flat_map(|group| &group.items)
            .all(|item| item.pid != 500)
    );
    assert_eq!(
        breakdown.total.rss_mb,
        620 + 38 + 26 + 164 + 212 + 124 + 16 + 286,
        "every process of t_a and below counts once"
    );
}

#[test]
fn a_subsessions_own_sheet_shows_only_its_part() {
    let breakdown = Breakdown::of("t_c", &desktop(), &parents());
    let parts: Vec<Part> = breakdown.groups.iter().map(|group| group.part).collect();
    assert_eq!(parts, [Part::Harness, Part::Subsessions, Part::Commands]);
    assert_eq!(group(&breakdown, Part::Harness).items[0].label, "codex");
}

#[test]
fn an_empty_part_is_left_out() {
    let breakdown = Breakdown::of("t_b", &desktop(), &parents());
    let parts: Vec<Part> = breakdown.groups.iter().map(|group| group.part).collect();
    assert_eq!(parts, [Part::Harness]);
    assert!(Breakdown::of("t_none", &desktop(), &parents()).groups.is_empty());
}

#[test]
fn the_largest_part_by_the_metric_opens_and_leads() {
    let breakdown = Breakdown::of("t_a", &desktop(), &parents());
    assert_eq!(breakdown.opens(Metric::Memory), Some(Part::Harness));
    assert_eq!(breakdown.opens(Metric::Cpu), Some(Part::Builds));
    let order: Vec<Part> = breakdown.ordered(Metric::Cpu).iter().map(|group| group.part).collect();
    assert_eq!(order[0], Part::Builds);
    // Nothing reads or writes: nothing opens by itself.
    assert_eq!(breakdown.opens(Metric::DiskIo), None);
    let share = breakdown.share(Part::Harness, Metric::Memory);
    assert!((share - 620.0 / f64::from(breakdown.total.rss_mb)).abs() < 1e-9);
}

#[test]
fn only_the_sessions_own_trees_can_be_stopped_one_by_one() {
    let breakdown = Breakdown::of("t_a", &desktop(), &parents());
    assert!(breakdown.stoppable(210), "the dev server");
    assert!(breakdown.stoppable(220), "the build");
    assert!(breakdown.stoppable(203), "a server");
    assert!(!breakdown.stoppable(200), "the harness is the session's Stop");
    assert!(!breakdown.stoppable(201), "Nexus's own helper");
    assert!(!breakdown.stoppable(300), "a subsession stops from its own sheet");
    assert!(!breakdown.stoppable(222), "a process inside a tree");
}

#[test]
fn rolled_up_totals_count_each_subsession_in_every_ancestor() {
    let rolled = rolled_up(&desktop(), &parents());
    assert_eq!(rolled["t_d"].rss_mb, 26);
    assert_eq!(rolled["t_c"].rss_mb, 206 + 54 + 26);
    assert_eq!(
        rolled["t_a"].rss_mb,
        Breakdown::of("t_a", &desktop(), &parents()).total.rss_mb
    );
    // A loop in the parents does not hang.
    let looped = HashMap::from([("x".to_string(), "y".to_string()), ("y".to_string(), "x".to_string())]);
    let procs = [process(1, 0, Role::Harness, "claude", &[], Some("x"), 5)];
    assert_eq!(rolled_up(&procs, &looped)["y"].rss_mb, 5);
    assert!(descendants("x", &looped).contains("y"));
}

#[test]
fn a_shells_command_reads_without_the_agents_wrapping() {
    let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    assert_eq!(
        shell_command(&args(&["-c", "cargo   build"])).as_deref(),
        Some("cargo build")
    );
    assert_eq!(
        shell_command(&args(&[
            "-c",
            "-l",
            "source /s.sh && eval 'echo '\\''hi'\\''' < /dev/null"
        ]))
        .as_deref(),
        Some("echo 'hi'")
    );
    assert_eq!(shell_command(&args(&["-lc", "ls"])).as_deref(), Some("ls"));
    assert_eq!(shell_command(&args(&["-i"])), None);
}
