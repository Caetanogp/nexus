use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use serde_json::{Value, json};

use super::*;
use crate::event::{ThreadSummary, Usage};
use crate::store::Store;
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Result};

const SCOPE: &str = "gw|org";

struct Quiet;

impl Host for Quiet {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { Err("no launches here".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
}

/// Every session and project in the store, but those in `denied`.
struct Allowed<'a> {
    workbench: &'a Workbench,
    denied: HashSet<&'static str>,
}

impl Targets for Allowed<'_> {
    fn session(&self, id: &str) -> std::result::Result<ThreadRecord, OrchError> {
        if self.denied.contains(id) {
            return Err(OrchError::new(OrchCode::NotYourSession, "not yours"));
        }
        self.workbench
            .record(id)
            .map_err(|_| OrchError::new(OrchCode::BadInput, "no such session"))
    }
    fn sessions(&self) -> std::result::Result<Vec<ThreadRecord>, OrchError> {
        Ok(self
            .workbench
            .store()
            .threads(SCOPE)?
            .into_iter()
            .filter(|record| !self.denied.contains(record.summary.id.as_str()))
            .collect())
    }
    fn project(&self, id: &str) -> std::result::Result<Project, OrchError> {
        if self.denied.contains(id) {
            return Err(OrchError::new(OrchCode::NotYourSession, "not yours"));
        }
        Ok(self.workbench.project(id)?)
    }
    fn projects(&self) -> std::result::Result<Vec<Project>, OrchError> {
        Ok(self.workbench.projects()?)
    }
}

struct Bench {
    workbench: Workbench,
    project: Project,
    dir: PathBuf,
}

impl Drop for Bench {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn record(id: &str, project_id: &str, title: &str) -> ThreadRecord {
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": id, "projectId": project_id, "title": title, "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("a summary");
    ThreadRecord {
        summary,
        native_id: "n".into(),
        native_started: false,
        scope: SCOPE.into(),
        fork_from: None,
        seed: None,
        automatic_title: false,
        delivered_seq: 0,
        halt: None,
    }
}

/// A store with one project and sessions `a`, `b` and `c` in it.
fn bench() -> Bench {
    let dir = std::env::temp_dir().join(format!("nexus-app-actions-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let config = Config {
        scope: SCOPE.into(),
        shell: crate::process::Shell::sh(),
        ..Config::default()
    };
    let workbench = Workbench::new(Store::in_memory().expect("a store"), Arc::new(Quiet), config).expect("a workbench");
    let project = workbench.add_project(&dir).expect("a project");
    for (id, title) in [("a", "Fix the login"), ("b", "Write docs"), ("c", "Fix the build")] {
        workbench
            .store()
            .insert_thread(&record(id, &project.id, title))
            .expect("saved");
    }
    Bench {
        workbench,
        project,
        dir,
    }
}

impl Bench {
    fn targets(&self) -> Allowed<'_> {
        Allowed {
            workbench: &self.workbench,
            denied: HashSet::new(),
        }
    }

    fn run(&self, id: &str, args: Value) -> std::result::Result<Outcome, OrchError> {
        run_store(&self.workbench, &self.targets(), action(id).expect("an action"), &args)
    }

    /// Runs each undo step, as the Undo notice will.
    fn undo(&self, outcome: &Outcome) {
        for step in &outcome.undo {
            self.run(step.id, step.args.clone()).expect("undone");
        }
    }

    fn summary(&self, id: &str) -> ThreadSummary {
        self.workbench.record(id).expect("a session").summary
    }
}

#[test]
fn every_action_has_a_unique_id_an_object_schema_and_a_tier_that_fits_it() {
    let mut seen = HashSet::new();
    for action in CATALOG {
        assert!(seen.insert(action.id), "{} twice", action.id);
        assert!(action.id.contains('.'), "{}: ids are noun.verb", action.id);
        let schema = (action.args)();
        assert_eq!(schema["type"], "object", "{}", action.id);
        assert_eq!(schema["additionalProperties"], false, "{}", action.id);
        let reads = [".list", ".read", ".get", ".help", ".status"]
            .iter()
            .any(|read| action.id.ends_with(read));
        assert_eq!(action.tier == Tier::Read, reads, "{}", action.id);
        assert!(action.summary.len() <= 100, "{}: one short line", action.id);
    }
}

/// The palette and the shortcuts read the catalog: each shortcut runs one action, and the palette runs as they are
/// only the window actions with nothing to fill in.
#[test]
fn the_palette_and_shortcuts_read_one_entry_per_action() {
    let mut shortcuts = HashSet::new();
    for action in CATALOG {
        let Some(ui) = action.ui else { continue };
        assert!(!ui.title.is_empty() && !ui.group.is_empty(), "{}", action.id);
        if let Some(shortcut) = ui.shortcut {
            assert!(shortcuts.insert(shortcut), "{shortcut} runs two actions");
            assert_eq!(by_shortcut(shortcut).map(|found| found.id), Some(action.id));
        }
    }
    assert!(by_shortcut("no-such-key").is_none());
    let bare: Vec<&str> = bare().map(|(action, _)| action.id).collect();
    assert_eq!(bare, ["side_pane.toggle", "layout.theme"]);
    let side_pane = action("side_pane.toggle").expect("in the catalog");
    assert_eq!(
        window::bare_command(side_pane),
        Some(Ok(WindowCommand::SidePane { open: None }))
    );
    // With nothing filled in, the theme layout action is the palette's Reset layout to default.
    let layout = action("layout.theme").expect("in the catalog");
    assert_eq!(
        window::bare_command(layout),
        Some(Ok(WindowCommand::ThemeLayout { on: false }))
    );
    // A store action has no window command, and a runner that needs a target finds none.
    assert_eq!(window::bare_command(action("session.archive").expect("archive")), None);
    let fold = window::bare_command(action("project.fold").expect("fold")).expect("a window action");
    assert_eq!(fold.map_err(|error| error.code), Err(OrchCode::BadInput));
}

#[test]
fn find_ranks_by_matched_words_and_lists_everything_for_no_query() {
    assert_eq!(find(None).len(), CATALOG.len());
    assert_eq!(find(Some("  ")).len(), CATALOG.len());
    let ids: Vec<&str> = find(Some("archive session")).iter().map(|action| action.id).collect();
    assert_eq!(ids.first(), Some(&"session.archive"));
    assert!(ids.contains(&"project.archive"));
    assert!(find(Some("Kubernetes")).is_empty());
    assert_eq!(
        find(Some("PIN project")).first().map(|action| action.id),
        Some("project.pin")
    );
}

#[test]
fn archive_changes_only_what_is_not_archived_and_its_undo_restores_it() {
    let bench = bench();
    bench
        .run("session.archive", json!({"session_ids": ["a"]}))
        .expect("archived");
    let outcome = bench
        .run("session.archive", json!({"session_ids": ["a", "b", "b"]}))
        .expect("archived");
    assert_eq!(outcome.result, json!({"archived": ["b"]}));
    assert_eq!(
        outcome.undo,
        vec![Step {
            id: "session.restore",
            args: json!({"session_ids": ["b"]})
        }]
    );
    assert!(bench.summary("b").archived);
    bench.undo(&outcome);
    assert!(!bench.summary("b").archived);
    assert!(bench.summary("a").archived, "the earlier archive stays");
}

/// Restore brings back archived and settled sessions alike: the way an agent reaches a dormant session. Its undo
/// archives again only the ones that were archived; the list marks a settled one.
#[test]
fn restore_brings_back_archived_and_settled_sessions() {
    let bench = bench();
    bench
        .run("session.archive", json!({"session_ids": ["a"]}))
        .expect("archived");
    bench
        .workbench
        .update(
            "b",
            crate::ThreadPatch {
                settled: Some(true),
                ..crate::ThreadPatch::default()
            },
        )
        .expect("settled");
    assert!(bench.summary("a").dormant() && bench.summary("b").dormant());
    let listed = bench.run("session.list", json!({})).expect("listed");
    let settled: Vec<&str> = listed.result["sessions"]
        .as_array()
        .expect("a list")
        .iter()
        .filter(|row| row["settled"] == true)
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(settled, ["b"]);

    let outcome = bench
        .run("session.restore", json!({"session_ids": ["a", "b", "c"]}))
        .expect("restored");
    assert_eq!(outcome.result, json!({"restored": ["a", "b"]}));
    assert!(!bench.summary("a").dormant() && !bench.summary("b").dormant());
    assert_eq!(
        outcome.undo,
        vec![Step {
            id: "session.archive",
            args: json!({"session_ids": ["a"]})
        }]
    );
}

#[test]
fn one_target_the_caller_may_not_touch_refuses_the_whole_call() {
    let bench = bench();
    let mut targets = bench.targets();
    targets.denied.insert("c");
    let refused = run_store(
        &bench.workbench,
        &targets,
        action("session.archive").expect("an action"),
        &json!({"session_ids": ["a", "c"]}),
    )
    .expect_err("refused");
    assert_eq!(refused.code, OrchCode::NotYourSession);
    assert!(!bench.summary("a").archived, "nothing changed");
    let listed = run_store(
        &bench.workbench,
        &targets,
        action("session.list").expect("an action"),
        &Value::Null,
    )
    .expect("listed");
    let ids: Vec<&str> = listed.result["sessions"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert!(!ids.contains(&"c"));
}

#[test]
fn list_filters_by_project_title_and_archive() {
    let bench = bench();
    let titles = |args: Value| -> Vec<String> {
        let outcome = bench.run("session.list", args).expect("listed");
        assert!(outcome.undo.is_empty());
        let mut titles: Vec<String> = outcome.result["sessions"]
            .as_array()
            .expect("a list")
            .iter()
            .filter_map(|row| row["title"].as_str().map(str::to_string))
            .collect();
        titles.sort();
        titles
    };
    assert_eq!(titles(json!({"query": "fix"})), ["Fix the build", "Fix the login"]);
    assert_eq!(titles(json!({"project_id": "elsewhere"})), Vec::<String>::new());
    assert_eq!(titles(json!({"project_id": bench.project.id})).len(), 3);
    bench
        .run("session.archive", json!({"session_ids": ["b"]}))
        .expect("archived");
    assert_eq!(titles(json!({"archived": true})), ["Write docs"]);
    assert_eq!(titles(json!({})).len(), 2);
}

#[test]
fn pin_rename_and_snooze_each_undo_to_the_state_before() {
    let bench = bench();
    let pinned = bench
        .run("session.pin", json!({"session_ids": ["a", "b"]}))
        .expect("pinned");
    assert!(bench.summary("a").pinned && bench.summary("b").pinned);
    bench.undo(&pinned);
    assert!(!bench.summary("a").pinned && !bench.summary("b").pinned);

    let renamed = bench
        .run("session.rename", json!({"session_id": "a", "title": "  Login fix "}))
        .expect("renamed");
    assert_eq!(bench.summary("a").title, "Login fix");
    bench.undo(&renamed);
    assert_eq!(bench.summary("a").title, "Fix the login");
    assert!(
        bench
            .run("session.rename", json!({"session_id": "a", "title": " "}))
            .is_err()
    );

    bench
        .run("session.snooze", json!({"session_ids": ["a"], "minutes": 60}))
        .expect("snoozed");
    let first = bench.summary("a").aside.snoozed_until.expect("snoozed");
    let again = bench
        .run("session.snooze", json!({"session_ids": ["a", "b"], "minutes": 120}))
        .expect("snoozed");
    assert_eq!(again.undo.len(), 2);
    bench.undo(&again);
    assert_eq!(bench.summary("a").aside.snoozed_until, Some(first));
    assert!(
        bench
            .summary("b")
            .aside
            .snoozed_until
            .is_none_or(|at| at <= chrono::Utc::now().timestamp_millis())
    );
}

#[test]
fn projects_pin_archive_and_undo() {
    let bench = bench();
    let id = bench.project.id.clone();
    let pinned = bench.run("project.pin", json!({"project_ids": [id]})).expect("pinned");
    assert!(bench.workbench.project(&id).expect("a project").pinned);
    bench.undo(&pinned);
    assert!(!bench.workbench.project(&id).expect("a project").pinned);
    let archived = bench
        .run("project.archive", json!({"project_ids": [id]}))
        .expect("archived");
    assert!(bench.workbench.project(&id).expect("a project").archived);
    bench.undo(&archived);
    assert!(!bench.workbench.project(&id).expect("a project").archived);
    let listed = bench.run("project.list", json!({})).expect("listed");
    assert_eq!(listed.result["projects"][0]["id"], id.as_str());
}

#[test]
fn ids_are_one_to_the_cap_and_arguments_are_one_object() {
    let bench = bench();
    for args in [
        json!({}),
        json!({"session_ids": []}),
        json!({"session_ids": "a"}),
        json!({"session_ids": [1]}),
        json!({"session_ids": vec!["a"; MAX_ITEMS + 1]}),
        json!(["a"]),
    ] {
        let refused = bench.run("session.archive", args.clone()).expect_err("refused");
        assert_eq!(refused.code, OrchCode::BadInput, "{args}");
    }
    // Repeats count once toward the cap.
    let many: Vec<&str> = std::iter::repeat_n("a", MAX_ITEMS).collect();
    bench
        .run("session.archive", json!({ "session_ids": many }))
        .expect("archived");
}

/// Every list an action takes is capped at [`MAX_ITEMS`] in its schema, and its runner refuses more, before it looks
/// anything up.
#[test]
fn every_runner_refuses_more_than_the_cap() {
    let bench = bench();
    let mut capped = 0;
    for action in CATALOG {
        let schema = (action.args)();
        let Some(properties) = schema["properties"].as_object() else {
            continue;
        };
        for (name, property) in properties {
            if property["type"] != "array" {
                continue;
            }
            assert_eq!(property["maxItems"], MAX_ITEMS, "{}: {name} has no cap", action.id);
            let mut args = serde_json::Map::new();
            for required in schema["required"].as_array().into_iter().flatten() {
                let required = required.as_str().expect("a name");
                let value = match properties[required]["type"].as_str() {
                    Some("boolean") => json!(true),
                    Some("integer" | "number") => json!(1),
                    _ => json!("x"),
                };
                args.insert(required.into(), value);
            }
            // A snooze needs one of minutes or until_ms; neither is required alone.
            if properties.contains_key("minutes") {
                args.insert("minutes".into(), json!(1));
            }
            let many: Vec<String> = (0..=MAX_ITEMS).map(|n| format!("id{n}")).collect();
            args.insert(name.clone(), json!(many));
            let refused = match action.runs {
                Runs::Store(_) => bench.run(action.id, Value::Object(args)).map(|_| ()),
                // A window runner refuses before any window is asked.
                Runs::Window(run) => run(&bench.targets(), &args).map(|_| ()),
                Runs::Undo | Runs::Mcp(_) | Runs::AcpSetup(_) => continue,
            }
            .expect_err("refused");
            assert_eq!(refused.code, OrchCode::BadInput, "{}", action.id);
            assert!(
                refused.message.contains(&format!("1 to {MAX_ITEMS}")),
                "{}: {}",
                action.id,
                refused.message
            );
            capped += 1;
        }
    }
    // session archive, restore, pin, snooze; project create (repos), pin, archive, restore, fold.
    assert_eq!(capped, 9);
}

#[test]
fn a_snooze_ends_after_minutes_or_at_a_time_and_zero_wakes() {
    let now = 1_000_000;
    let until = |args: Value| store::snooze_until_for_tests(args.as_object().expect("an object"), now);
    assert_eq!(until(json!({"minutes": 2})), Ok(Some(now + 120_000)));
    assert_eq!(until(json!({"minutes": 0})), Ok(None));
    assert_eq!(until(json!({"until_ms": 0})), Ok(None));
    assert_eq!(until(json!({"until_ms": now - 1})), Ok(None));
    assert_eq!(until(json!({"until_ms": now + 5})), Ok(Some(now + 5)));
    for args in [
        json!({}),
        json!({"minutes": 1, "until_ms": now + 5}),
        json!({"minutes": -1}),
        json!({"minutes": 1.5}),
        json!({"minutes": 30 * 24 * 60 + 1}),
    ] {
        assert!(until(args.clone()).is_err(), "{args}");
    }
}
