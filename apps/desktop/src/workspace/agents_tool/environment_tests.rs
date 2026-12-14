use super::{Environment, Field, environment_rows, live_services, payer, pull_request_label};
use nexus_workbench::crew_fold::{Activity, AgentStatus, Crew, fold_crew};
use nexus_workbench::event::{SessionAgent, StoredEvent, Via, WbEvent};
use serde_json::json;

fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

/// The rows as the grid reads them: "Label · value".
fn environment_lines(env: &Environment) -> Vec<String> {
    environment_rows(env)
        .into_iter()
        .map(|(field, value)| format!("{} · {value}", field.label()))
        .collect()
}

fn lines(branch: Option<&str>, services: &[&str], ports: &[&str], payer: &str) -> Vec<String> {
    environment_lines(&Environment {
        computer: "This computer",
        folder: "~/code/app",
        branch,
        removed: false,
        services: &owned(services),
        ports: &owned(ports),
        payer,
    })
}

#[test]
fn a_session_on_a_plan_names_the_plan() {
    let plan = payer(Via::Subscription, SessionAgent::Claude);
    assert_eq!(
        lines(Some("main"), &[], &[], &plan),
        [
            "Computer · This computer",
            "Folder · ~/code/app",
            "Branch · main",
            "Who pays · Your Claude plan",
        ]
    );
}

#[test]
fn a_session_on_nexus_credit_names_the_gateway() {
    let gateway = payer(Via::Nexus, SessionAgent::Claude);
    assert_eq!(
        lines(Some("main"), &[], &[], &gateway),
        [
            "Computer · This computer",
            "Folder · ~/code/app",
            "Branch · main",
            "Who pays · Nexus Gateway · API",
        ]
    );
}

#[test]
fn a_session_with_no_branch_shows_no_branch_line() {
    assert_eq!(
        lines(None, &[], &[], "Nexus Gateway · API"),
        [
            "Computer · This computer",
            "Folder · ~/code/app",
            "Who pays · Nexus Gateway · API"
        ]
    );
}

#[test]
fn a_session_with_services_lists_them_before_their_ports() {
    assert_eq!(
        lines(
            Some("main"),
            &["npm run dev", "cargo run"],
            &["3000", "5173"],
            "Nexus Gateway · API"
        ),
        [
            "Computer · This computer",
            "Folder · ~/code/app",
            "Branch · main",
            "Services · npm run dev, cargo run",
            "Ports · 3000, 5173",
            "Who pays · Nexus Gateway · API",
        ]
    );
}

#[test]
fn no_services_or_ports_shows_neither_line() {
    let shown = lines(Some("main"), &[], &[], "Nexus Gateway · API");
    assert!(
        shown
            .iter()
            .all(|line| !line.starts_with("Ports") && !line.starts_with("Services")),
        "{shown:?}"
    );
    assert!(shown.iter().all(|line| !line.contains("none")), "{shown:?}");
}

#[test]
fn a_removed_worktree_says_so_before_the_payer() {
    let shown = environment_lines(&Environment {
        computer: "Build box",
        folder: "/srv/app",
        branch: Some("feature"),
        removed: true,
        services: &[],
        ports: &[],
        payer: "Nexus Gateway · API",
    });
    assert_eq!(shown[3], "Worktree · Removed");
    assert_eq!(shown.last().map(String::as_str), Some("Who pays · Nexus Gateway · API"));
}

#[test]
fn only_paths_and_branches_copy() {
    let copyable: Vec<_> = [
        Field::Computer,
        Field::Folder,
        Field::Branch,
        Field::Worktree,
        Field::Services,
        Field::Ports,
        Field::WhoPays,
    ]
    .into_iter()
    .filter(|field| field.copyable())
    .collect();
    assert_eq!(copyable, [Field::Folder, Field::Branch]);
}

#[test]
fn a_pull_request_is_named_by_its_repository_and_number() {
    assert_eq!(
        pull_request_label("https://github.com/nexus-xyz/nexus/pull/1012"),
        "nexus-xyz/nexus#1012"
    );
    assert_eq!(pull_request_label("not a link"), "Pull request");
}

#[test]
fn the_environment_never_shows_money() {
    let money = regex::Regex::new(r"\d\.\d").unwrap();
    for via in [Via::Nexus, Via::Subscription] {
        for agent in [SessionAgent::Claude, SessionAgent::Nexus] {
            let who = payer(via, agent);
            for shown in [
                lines(Some("main"), &["npm run dev", "cargo run"], &["3000", "5173"], &who),
                lines(None, &[], &[], &who),
            ] {
                for line in &shown {
                    let lower = line.to_lowercase();
                    assert!(!line.contains('$'), "{line}");
                    assert!(!line.contains("USD"), "{line}");
                    assert!(!lower.contains("cost"), "{line}");
                    assert!(!money.is_match(line), "{line}");
                }
            }
        }
    }
}

fn background(seq: i64, id: &str, command: &str) -> StoredEvent {
    StoredEvent {
        thread_id: "t".into(),
        seq,
        at: seq * 1000,
        event: WbEvent::Tool {
            id: id.into(),
            name: "Bash".into(),
            input: json!({"command": command, "run_in_background": true}),
            parent: None,
        },
    }
}

/// Background commands, the first of which printed its address.
fn crew(commands: &[(&str, &str)]) -> Crew {
    let events: Vec<_> = commands
        .iter()
        .enumerate()
        .map(|(at, (id, command))| background(at as i64 + 1, id, command))
        .collect();
    let mut crew = fold_crew(&events, SessionAgent::Claude);
    for node in &mut crew.nodes {
        if node.id == commands[0].0 {
            node.recent = vec![Activity {
                text: "Local: http://localhost:5173/".into(),
                at: 0,
            }];
        }
    }
    crew
}

#[test]
fn live_services_come_from_the_running_commands_once_each() {
    let crew = crew(&[
        ("web", "npm run dev"),
        ("api", "PORT=3000 cargo run"),
        ("again", "npm run dev"),
        ("test", "cargo test"),
    ]);
    let (services, ports) = live_services(&crew);
    assert_eq!(services, ["npm run dev", "PORT=3000 cargo run"]);
    assert_eq!(ports, ["5173", "3000"]);
}

#[test]
fn a_finished_command_shows_no_service_or_port() {
    let mut crew = crew(&[("web", "npm run dev")]);
    for node in &mut crew.nodes {
        if node.id == "web" {
            node.status = AgentStatus::Done;
        }
    }
    assert_eq!(live_services(&crew), (vec![], vec![]));
}

#[test]
fn a_running_command_with_no_port_is_no_service() {
    let mut crew = crew(&[("watch", "cargo watch -x check")]);
    for node in &mut crew.nodes {
        node.recent.clear();
    }
    assert_eq!(live_services(&crew), (vec![], vec![]));
}

#[test]
fn a_long_command_line_is_cut_to_forty_characters() {
    let long = "PORT=4000 node --inspect server/index.js --watch --env-file=.env.local";
    let (services, _) = live_services(&crew(&[("web", long)]));
    assert_eq!(services, ["PORT=4000 node --inspect server/index.j…"]);
    assert_eq!(services[0].chars().count(), 40);
}
