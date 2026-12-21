//! The app toolset end to end: the tools' answers, the policy gate and whose sessions an agent may touch.

use std::sync::Arc;

use futures::future::BoxFuture;
use serde_json::{Map, Value, json};

use super::*;
use crate::event::{ThreadSummary, Usage};
use crate::store::{Store, ThreadRecord};
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd};

const SCOPE: &str = "gw|org";

/// Keeps the notices the windows would show, and the window commands. No window is open until `window_open`; an open
/// one answers each command with the command and its caller.
#[derive(Default)]
struct Quiet {
    notices: std::sync::Mutex<Vec<crate::app_actions::Notice>>,
    window_open: std::sync::atomic::AtomicBool,
    windows: std::sync::Mutex<Vec<crate::app_actions::WindowCall>>,
    /// The answer the next command gets instead, once.
    next_answer: std::sync::Mutex<Option<Value>>,
}

impl Host for Quiet {
    fn window(&self, call: crate::app_actions::WindowCall) -> Result<Value, crate::linked::OrchError> {
        if !self.window_open.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(crate::app_actions::window::unavailable());
        }
        self.windows.lock().expect("windows").push(call.clone());
        if let Some(answer) = self.next_answer.lock().expect("the next answer").take() {
            return Ok(answer);
        }
        // A fold changes every project it names; the side pane always moves.
        Ok(match &call.command {
            crate::app_actions::WindowCommand::FoldProjects { project_ids, folded } => {
                json!({"changed": project_ids, "folded": folded})
            }
            crate::app_actions::WindowCommand::SidePane { open } => {
                json!({"open": open.unwrap_or(true), "changed": true})
            }
            crate::app_actions::WindowCommand::ThemeLayout { on } => json!({"on": on, "changed": true}),
            // As a managed policy that holds Open at login; every other setting was "system" before.
            crate::app_actions::WindowCommand::SetSetting { key, .. } if key == "open-at-login" => {
                return Err(crate::linked::OrchError::new(
                    crate::linked::OrchCode::PolicyLocked,
                    "managed",
                ));
            }
            crate::app_actions::WindowCommand::SetSetting { key, value } => {
                json!({"key": key, "value": value, "was": "system", "changed": true})
            }
            // Every folder was in prj_1 before.
            crate::app_actions::WindowCommand::UnlinkFolder { project_id, .. } => {
                json!({"project_id": project_id, "was": "prj_1", "changed": true, "scope": SCOPE})
            }
            // Every folder was in no project before; the window lists each one's repository.
            crate::app_actions::WindowCommand::LinkFolder {
                project_id,
                gateway_project_id,
                ..
            } => json!({"project_id": project_id, "gateway_project_id": gateway_project_id, "was": null,
                "changed": true, "scope": SCOPE, "repo_key": "github.com/acme/web"}),
            _ => json!({ "ran": call.command, "for": call.caller }),
        })
    }
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { Err("no launches here".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, emit: Emit) {
        if let Emit::AppAction(notice) = emit {
            self.notices.lock().expect("notices").push(notice);
        }
    }
}

fn record(id: &str, project_id: &str, mode: &str, scope: &str) -> ThreadRecord {
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": id, "projectId": project_id, "title": id, "agent": "claude", "model": null,
        "permissionMode": mode, "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("a summary");
    ThreadRecord {
        summary,
        native_id: "n".into(),
        native_started: false,
        scope: scope.into(),
        fork_from: None,
        seed: None,
        automatic_title: false,
        delivered_seq: 0,
        halt: None,
    }
}

struct Bench {
    workbench: Workbench,
    host: Arc<Quiet>,
    dirs: Vec<std::path::PathBuf>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        for dir in &self.dirs {
            std::fs::remove_dir_all(dir).ok();
        }
    }
}

/// Two projects. The caller `lead` works in the first; `other` is in the second; `plan` is a caller in Plan mode;
/// `foreign` is in another organization; `side` is a side chat.
fn bench() -> Bench {
    let config = Config {
        scope: SCOPE.into(),
        shell: crate::process::Shell::sh(),
        ..Config::default()
    };
    let host = Arc::new(Quiet::default());
    let workbench = Workbench::new(Store::in_memory().expect("a store"), host.clone(), config).expect("a workbench");
    let mut dirs = Vec::new();
    let mut projects = Vec::new();
    for _ in 0..2 {
        let dir = std::env::temp_dir().join(format!("nexus-app-tools-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("a folder");
        projects.push(workbench.add_project(&dir).expect("a project"));
        dirs.push(dir);
    }
    let mut side = record("side", &projects[0].id, "default", SCOPE);
    side.summary.side_chat = true;
    for record in [
        record("lead", &projects[0].id, "default", SCOPE),
        record("plan", &projects[0].id, "plan", SCOPE),
        record("other", &projects[1].id, "default", SCOPE),
        record("foreign", &projects[1].id, "default", "gw|another-org"),
        side,
    ] {
        workbench.store().insert_thread(&record).expect("saved");
    }
    Bench { workbench, host, dirs }
}

impl Bench {
    async fn call(&self, caller: &str, name: &str, args: Value) -> (bool, Value) {
        let args: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
        let answer = call(&self.workbench, caller, None, name, &args)
            .await
            .expect("one of the tools");
        let text = answer["content"][0]["text"].as_str().expect("text");
        (answer["isError"] == true, serde_json::from_str(text).expect("JSON"))
    }

    fn archived(&self, id: &str) -> bool {
        self.workbench.record(id).expect("a session").summary.archived
    }
}

#[tokio::test]
async fn an_agent_archives_a_session_in_another_project() {
    let bench = bench();
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.archive", "args": {"session_ids": ["other"]}}),
        )
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["status"], "done");
    assert_eq!(answer["result"], json!({"archived": ["other"]}));
    assert!(answer["undo"].as_str().is_some_and(|token| token.starts_with("u_")));
    assert!(bench.archived("other"));
}

#[tokio::test]
async fn a_change_returns_an_undo_token_the_agent_may_use_once() {
    let bench = bench();
    let (_, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.archive", "args": {"session_ids": ["other"]}}),
        )
        .await;
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    // Another session can't use it.
    let (failed, refused) = bench
        .call("other", DO, json!({"id": "app.undo", "args": {"token": token}}))
        .await;
    assert!(failed);
    assert_eq!(refused["code"], "bad_input");
    assert!(bench.archived("other"));
    let (failed, undone) = bench
        .call("lead", DO, json!({"id": "app.undo", "args": {"token": token}}))
        .await;
    assert!(!failed, "{undone}");
    assert_eq!(
        undone["result"]["undone"][0],
        json!({"id": "session.restore", "result": {"restored": ["other"]}})
    );
    assert!(!bench.archived("other"));
    // Once only.
    let (failed, again) = bench
        .call("lead", DO, json!({"id": "app.undo", "args": {"token": token}}))
        .await;
    assert!(failed);
    assert_eq!(again["code"], "bad_input");
    assert!(!bench.archived("other"));
}

#[tokio::test]
async fn the_person_sees_a_notice_naming_the_session_and_undoes_it() {
    let bench = bench();
    let (_, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.pin", "args": {"session_ids": ["other", "plan"]}}),
        )
        .await;
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    let notices = bench.host.notices.lock().expect("notices").clone();
    assert_eq!(
        notices,
        [crate::app_actions::Notice {
            thread_id: "lead".into(),
            action: "session.pin".into(),
            text: "“lead” pinned 2 sessions.".into(),
            undo: Some(token.clone()),
        }]
    );
    // The session that acted keeps a record of it; the sessions it touched don't.
    assert_eq!(
        bench.notices("lead"),
        ["App action session.pin: pinned 2 sessions (other, plan)."]
    );
    assert!(bench.notices("other").is_empty());
    let undone = bench.workbench.undo_app_action(&token, None).expect("undone");
    assert_eq!(undone["undone"][0]["id"], "session.pin");
    assert!(!bench.workbench.record("other").expect("a session").summary.pinned);
    assert!(bench.workbench.undo_app_action(&token, None).is_err());
}

impl Bench {
    /// The person's answer to `request` of `caller`, on a blocking thread as the app's command runs it.
    async fn answer(&self, caller: &str, request: &str, approve: bool) -> crate::Result<Value> {
        let (workbench, caller, request) = (self.workbench.clone(), caller.to_string(), request.to_string());
        nexus_task::spawn_blocking(move || workbench.answer_app_action(&caller, &request, approve))
            .await
            .expect("answered")
    }

    fn requests(&self, id: &str) -> Vec<crate::app_actions::ActionRequest> {
        self.workbench.app_action_requests(id)
    }

    /// The notice rows in session `id`'s log.
    fn notices(&self, id: &str) -> Vec<String> {
        self.workbench
            .store()
            .events_after(id, 0)
            .expect("events")
            .into_iter()
            .filter_map(|row| match row.event {
                crate::event::WbEvent::Notice { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delete_waits_for_the_person_and_approve_deletes_it() {
    let bench = bench();
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.delete", "args": {"session_id": "other"}}),
        )
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["status"], "pending");
    let request = answer["request"].as_str().expect("a request id").to_string();
    let card = bench.requests("lead");
    assert_eq!(card.len(), 1);
    assert_eq!(card[0].id, request);
    assert_eq!(card[0].action, "session.delete");
    assert_eq!(card[0].question, "Delete “other”?");
    assert!(bench.workbench.record("other").is_ok(), "nothing is deleted yet");
    let done = bench.answer("lead", &request, true).await.expect("approved");
    assert_eq!(done["status"], "done");
    assert_eq!(done["result"]["deleted"], "other");
    assert!(bench.workbench.record("other").is_err(), "deleted");
    assert!(bench.requests("lead").is_empty());
    // The agent's answer, in its transcript since no agent runs here; the person's notice names the session.
    assert!(
        bench
            .notices("lead")
            .iter()
            .any(|text| text.contains(&request) && text.contains("\"done\"")),
        "{:?}",
        bench.notices("lead")
    );
    let notices = bench.host.notices.lock().expect("notices").clone();
    assert_eq!(notices.last().map(|n| n.text.as_str()), Some("“lead” deleted “other”."));
    assert!(notices.last().is_some_and(|n| n.undo.is_none()));
    // Answered once only.
    assert!(bench.answer("lead", &request, true).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn decline_refuses_with_declined_and_keeps_the_session() {
    let bench = bench();
    let (_, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.delete", "args": {"session_id": "other"}}),
        )
        .await;
    let request = answer["request"].as_str().expect("a request id").to_string();
    // Another session can't answer it, and the person answers only the session that asked.
    assert!(bench.answer("other", &request, true).await.is_err());
    let declined = bench.answer("lead", &request, false).await.expect("declined");
    assert_eq!(declined, json!({"status": "declined"}));
    assert!(bench.workbench.record("other").is_ok());
    assert!(
        bench
            .notices("lead")
            .iter()
            .any(|text| text.contains(&request) && text.contains("\"declined\"")),
        "{:?}",
        bench.notices("lead")
    );
}

#[tokio::test]
async fn a_session_can_t_ask_to_delete_itself_or_what_is_not_the_persons_and_asks_are_capped() {
    let bench = bench();
    for (target, code) in [("lead", "bad_input"), ("foreign", "not_owned"), ("nope", "bad_input")] {
        let (failed, answer) = bench
            .call(
                "lead",
                DO,
                json!({"id": "session.delete", "args": {"session_id": target}}),
            )
            .await;
        assert!(failed, "{target}");
        assert_eq!(answer["code"], code, "{target}");
    }
    assert!(bench.requests("lead").is_empty());
    // Plan mode refuses it before any card.
    let (failed, answer) = bench
        .call(
            "plan",
            DO,
            json!({"id": "session.delete", "args": {"session_id": "other"}}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "plan_mode");
    for _ in 0..crate::app_actions::MAX_WAITING {
        let (failed, _) = bench
            .call(
                "lead",
                DO,
                json!({"id": "session.delete", "args": {"session_id": "other"}}),
            )
            .await;
        assert!(!failed);
    }
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.delete", "args": {"session_id": "other"}}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "bad_input");
    assert_eq!(bench.requests("lead").len(), crate::app_actions::MAX_WAITING);
    // The summary carries them, and the session waits for approval.
    let mut summary = bench.workbench.record("lead").expect("a session").summary;
    bench.workbench.fill_live_fields(&mut summary);
    assert_eq!(summary.action_requests.len(), crate::app_actions::MAX_WAITING);
    assert_eq!(summary.status, crate::event::ThreadStatus::Approval);
}

#[tokio::test]
async fn a_read_or_a_change_that_changed_nothing_has_no_undo_and_no_notice() {
    let bench = bench();
    let (_, listed) = bench.call("lead", DO, json!({"id": "session.list"})).await;
    assert!(listed.get("undo").is_none());
    let (_, restored) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.restore", "args": {"session_ids": ["other"]}}),
        )
        .await;
    assert_eq!(restored["result"], json!({"restored": []}));
    assert!(restored.get("undo").is_none());
    assert!(bench.host.notices.lock().expect("notices").is_empty());
    assert!(
        bench.notices("lead").is_empty(),
        "nothing changed, so nothing to record"
    );
}

#[tokio::test]
async fn sessions_of_another_organization_and_side_chats_are_not_the_persons() {
    let bench = bench();
    for target in ["foreign", "side"] {
        let (failed, answer) = bench
            .call(
                "lead",
                DO,
                json!({"id": "session.archive", "args": {"session_ids": [target]}}),
            )
            .await;
        assert!(failed);
        assert_eq!(answer["code"], "not_owned", "{target}");
        assert!(!bench.archived(target));
    }
    let (_, listed) = bench.call("lead", DO, json!({"id": "session.list"})).await;
    let ids: Vec<&str> = listed["result"]["sessions"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert!(ids.contains(&"other") && !ids.contains(&"foreign") && !ids.contains(&"side"));
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "session.archive", "args": {"session_ids": ["nope"]}}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "bad_input");
}

#[tokio::test]
async fn plan_mode_runs_reads_and_refuses_changes() {
    let bench = bench();
    let (failed, _) = bench.call("plan", DO, json!({"id": "session.list"})).await;
    assert!(!failed);
    let (failed, answer) = bench
        .call(
            "plan",
            DO,
            json!({"id": "session.pin", "args": {"session_ids": ["other"]}}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "plan_mode");
    assert!(!bench.workbench.record("other").expect("a session").summary.pinned);
}

#[tokio::test]
async fn a_caller_outside_the_signed_in_organization_is_refused() {
    let bench = bench();
    let (failed, answer) = bench.call("foreign", DO, json!({"id": "session.list"})).await;
    assert!(failed);
    assert_eq!(answer["code"], "org_mismatch");
}

#[tokio::test]
async fn find_lists_matches_and_do_refuses_an_unknown_id() {
    let bench = bench();
    let (failed, found) = bench.call("lead", FIND, json!({"query": "archive"})).await;
    assert!(!failed);
    let first = &found["actions"][0];
    assert_eq!(first["id"], "session.archive");
    assert_eq!(first["tier"], "reversible");
    assert_eq!(first["args"]["type"], "object");
    let (failed, answer) = bench.call("lead", DO, json!({"id": "session.delete_everything"})).await;
    assert!(failed);
    assert_eq!(answer["code"], "unknown_action");
    let (failed, answer) = bench.call("lead", DO, json!({})).await;
    assert!(failed);
    assert_eq!(answer["code"], "bad_input");
    assert!(
        call(&bench.workbench, "lead", None, "start_session", &Map::new())
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_window_action_with_no_window_open_answers_ui_unavailable() {
    let bench = bench();
    let (failed, answer) = bench.call("lead", DO, json!({"id": "window.read"})).await;
    assert!(failed);
    assert_eq!(answer["code"], "ui_unavailable");
    assert!(bench.host.windows.lock().expect("windows").is_empty());
    assert!(bench.host.notices.lock().expect("notices").is_empty());
}

#[tokio::test]
async fn a_window_action_goes_to_the_host_with_its_caller_and_runs_in_plan_mode_when_it_reads() {
    let bench = bench();
    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);
    for caller in ["lead", "plan"] {
        let (failed, answer) = bench.call(caller, DO, json!({"id": "window.read"})).await;
        assert!(!failed, "{answer}");
        assert_eq!(answer["status"], "done");
        assert_eq!(answer["result"], json!({"ran": {"command": "read"}, "for": caller}));
        assert!(answer.get("undo").is_none(), "a read has no undo");
    }
    let calls = bench.host.windows.lock().expect("windows").clone();
    assert_eq!(
        calls.iter().map(|call| call.caller.as_str()).collect::<Vec<_>>(),
        ["lead", "plan"]
    );
    // The gate still holds: another organization's session reaches no window.
    let (failed, answer) = bench.call("foreign", DO, json!({"id": "window.read"})).await;
    assert!(failed);
    assert_eq!(answer["code"], "org_mismatch");
    // Bad arguments are refused before the window.
    let (failed, answer) = bench
        .call("lead", DO, json!({"id": "window.read", "args": "all"}))
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "bad_input");
    assert_eq!(bench.host.windows.lock().expect("windows").len(), 2);
}

/// Taking a folder out of its Gateway project ends its pick in the store too, so it is no longer that project's copy
/// here; the undo puts it back in the project it was in, through the window.
#[tokio::test]
async fn an_unlinked_folder_stops_being_its_projects_copy_and_the_undo_links_it_back() {
    let bench = bench();
    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);
    let project = bench.workbench.record("other").expect("a session").summary.project_id;
    let pick = crate::project_links::ProjectLink {
        gateway_project_id: "prj_1".into(),
        repo_key: "github.com/acme/web".into(),
        local_project_id: project.clone(),
        manual: true,
        linked_at: 1,
        rev: 0,
    };
    bench
        .workbench
        .store()
        .set_project_links(SCOPE, std::slice::from_ref(&pick))
        .expect("linked");
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "project.unlink_folder", "args": {"project": project}}),
        )
        .await;
    assert!(!failed, "{answer}");
    let links = || bench.workbench.store().project_links(SCOPE).expect("the links read");
    assert!(links().is_empty(), "{:?}", links());
    // The window's links sent before the unlink arrive late: the pick stays out.
    bench
        .workbench
        .store()
        .set_project_links(SCOPE, std::slice::from_ref(&pick))
        .expect("written");
    assert!(links().is_empty(), "{:?}", links());
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    bench.workbench.undo_app_action(&token, Some("lead")).expect("undone");
    let last = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .last()
        .cloned()
        .expect("a call");
    assert_eq!(
        last.command,
        crate::app_actions::WindowCommand::LinkFolder {
            project_id: project.clone(),
            gateway_project_id: "prj_1".into(),
            restore: true,
            if_rev: None,
        }
    );
    // The undo's link is in the store before it answers.
    let back = links();
    assert_eq!(
        back.iter()
            .map(|link| (
                link.gateway_project_id.as_str(),
                link.local_project_id.as_str(),
                link.manual
            ))
            .collect::<Vec<_>>(),
        [("prj_1", project.as_str(), true)]
    );
}

/// The window's answer carries the revision its groups file gave the folder's pick or drop. An unlink sent again after
/// the store write failed changes nothing in the window, but its revision still drops the store's older pick. An
/// answer older than the store's pick changes nothing there.
#[tokio::test]
async fn a_link_write_carries_its_revision_so_a_retry_repairs_the_store_and_an_older_one_changes_nothing() {
    let bench = bench();
    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);
    let project = bench.workbench.record("other").expect("a session").summary.project_id;
    let links = || bench.workbench.store().project_links(SCOPE).expect("the links read");
    let pick = crate::project_links::ProjectLink {
        gateway_project_id: "prj_1".into(),
        repo_key: "github.com/acme/web".into(),
        local_project_id: project.clone(),
        manual: true,
        linked_at: 1,
        rev: 2,
    };
    bench
        .workbench
        .store()
        .set_project_links(SCOPE, std::slice::from_ref(&pick))
        .expect("linked");
    let answer = |value: Value| *bench.host.next_answer.lock().expect("the next answer") = Some(value);
    let unlink = json!({"id": "project.unlink_folder", "args": {"project": project}});
    // The window took the folder out before, at revision 3, but the store didn't hear: the retry tells it.
    answer(json!({"project_id": project, "was": null, "changed": false, "scope": SCOPE, "rev": 3}));
    let (failed, out) = bench.call("lead", DO, unlink.clone()).await;
    assert!(!failed, "{out}");
    assert!(links().is_empty(), "{:?}", links());
    // A link the window answered at revision 2, landing after the unlink, stays out.
    answer(
        json!({"project_id": project, "gateway_project_id": "prj_1", "was": null, "changed": true,
        "scope": SCOPE, "repo_key": "github.com/acme/web", "rev": 2}),
    );
    let link = json!({"id": "project.link_folder", "args": {"project": project, "gateway_project": "prj_1"}});
    let (failed, out) = bench.call("lead", DO, link.clone()).await;
    assert!(!failed, "{out}");
    assert!(links().is_empty(), "{:?}", links());
    // A later link goes in; an answer from an app before revisions that changed nothing writes nothing.
    answer(
        json!({"project_id": project, "gateway_project_id": "prj_1", "was": null, "changed": true,
        "scope": SCOPE, "repo_key": "github.com/acme/web", "rev": 4}),
    );
    let (failed, out) = bench.call("lead", DO, link).await;
    assert!(!failed, "{out}");
    answer(json!({"project_id": project, "was": "prj_1", "changed": false, "scope": SCOPE}));
    let (failed, out) = bench.call("lead", DO, unlink).await;
    assert!(!failed, "{out}");
    assert_eq!(
        links().iter().map(|link| (link.rev, link.manual)).collect::<Vec<_>>(),
        [(4, true)]
    );
}

/// A fold and the side pane are changes: the person gets an Undo notice, and the undo goes back to the window. Opening
/// a session or Settings moves only the view: no undo, no notice. Each checks its targets before the window.
#[tokio::test]
async fn window_changes_undo_through_the_window_and_views_have_no_undo() {
    let bench = bench();
    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);
    let project = bench.workbench.record("other").expect("a session").summary.project_id;
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "project.fold", "args": {"project_ids": [project]}}),
        )
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["result"], json!({"changed": [project], "folded": true}));
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    assert_eq!(
        bench
            .host
            .notices
            .lock()
            .expect("notices")
            .last()
            .map(|notice| notice.text.clone()),
        Some("“lead” folded 1 project.".to_string())
    );
    // The person's Undo reaches the window that showed the agent's session, with the fold reversed.
    bench.workbench.undo_app_action(&token, None).expect("undone");
    let last = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .last()
        .cloned()
        .expect("a call");
    assert_eq!(last.caller, "lead");
    assert_eq!(
        last.command,
        crate::app_actions::WindowCommand::FoldProjects {
            project_ids: vec![project.clone()],
            folded: false
        }
    );

    let (_, answer) = bench
        .call("lead", DO, json!({"id": "side_pane.toggle", "args": {"open": true}}))
        .await;
    assert_eq!(answer["result"], json!({"open": true, "changed": true}));
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    bench.workbench.undo_app_action(&token, Some("lead")).expect("undone");
    let last = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .last()
        .cloned()
        .expect("a call");
    assert_eq!(
        last.command,
        crate::app_actions::WindowCommand::SidePane { open: Some(false) }
    );

    // The palette's Reset layout to default runs with no arguments, and its undo puts the theme's layout back.
    let (_, answer) = bench.call("lead", DO, json!({"id": "layout.theme"})).await;
    assert_eq!(answer["result"], json!({"on": false, "changed": true}));
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    bench.workbench.undo_app_action(&token, Some("lead")).expect("undone");
    let last = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .last()
        .cloned()
        .expect("a call");
    assert_eq!(
        last.command,
        crate::app_actions::WindowCommand::ThemeLayout { on: true }
    );

    let notices = bench.host.notices.lock().expect("notices").len();
    for (id, args) in [
        ("session.open", json!({"session_id": "other"})),
        ("settings.open", json!({"section": "/settings/computer#servers"})),
    ] {
        let (failed, answer) = bench.call("lead", DO, json!({"id": id, "args": args})).await;
        assert!(!failed, "{answer}");
        assert!(answer.get("undo").is_none(), "{id}: Back returns, no undo");
    }
    assert_eq!(bench.host.notices.lock().expect("notices").len(), notices);
    let opened: Vec<_> = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .iter()
        .rev()
        .take(2)
        .cloned()
        .collect();
    assert_eq!(
        opened[0].command,
        crate::app_actions::WindowCommand::OpenSettings {
            section: "computer#servers".into()
        }
    );
    assert_eq!(
        opened[1].command,
        crate::app_actions::WindowCommand::OpenSession {
            session_id: "other".into()
        }
    );

    // Refused before the window: another organization's session, a side chat, Plan mode, an empty section.
    let asked = bench.host.windows.lock().expect("windows").len();
    for (caller, id, args, code) in [
        ("lead", "session.open", json!({"session_id": "foreign"}), "not_owned"),
        ("lead", "session.open", json!({"session_id": "side"}), "not_owned"),
        ("plan", "side_pane.toggle", json!({}), "plan_mode"),
        ("lead", "settings.open", json!({"section": " / "}), "bad_input"),
        ("lead", "side_pane.toggle", json!({"open": "yes"}), "bad_input"),
    ] {
        let (failed, answer) = bench.call(caller, DO, json!({"id": id, "args": args})).await;
        assert!(failed, "{id} {args}");
        assert_eq!(answer["code"], code, "{id} {args}: {answer}");
    }
    assert_eq!(bench.host.windows.lock().expect("windows").len(), asked);
}

/// Settings run in the window: a read runs in Plan mode, a change shows an Undo notice and its undo sets the value the
/// window had before. A key off the allowlist, or a value it does not take, never reaches the window; a value managed
/// policy holds comes back refused, with no notice.
#[tokio::test]
async fn settings_read_and_change_in_the_window_and_undo_restores_the_old_value() {
    let bench = bench();
    let (failed, answer) = bench.call("lead", DO, json!({"id": "setting.get"})).await;
    assert!(failed);
    assert_eq!(answer["code"], "ui_unavailable", "no window, no settings");
    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);

    let (failed, answer) = bench
        .call("plan", DO, json!({"id": "setting.get", "args": {"key": "theme"}}))
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(
        answer["result"]["ran"],
        json!({"command": "read_settings", "keys": ["theme"]})
    );

    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "setting.set", "args": {"key": "theme", "value": "Dark"}}),
        )
        .await;
    assert!(!failed, "{answer}");
    assert_eq!(answer["result"]["value"], "dark");
    let token = answer["undo"].as_str().expect("an undo token").to_string();
    assert_eq!(
        bench
            .host
            .notices
            .lock()
            .expect("notices")
            .last()
            .map(|notice| notice.text.clone()),
        Some("“lead” set theme to dark.".to_string())
    );
    bench.workbench.undo_app_action(&token, Some("lead")).expect("undone");
    let last = bench
        .host
        .windows
        .lock()
        .expect("windows")
        .last()
        .cloned()
        .expect("a call");
    assert_eq!(
        last.command,
        crate::app_actions::WindowCommand::SetSetting {
            key: "theme".into(),
            value: json!("system")
        }
    );

    let asked = bench.host.windows.lock().expect("windows").len();
    let notices = bench.host.notices.lock().expect("notices").len();
    for (caller, args, code) in [
        ("lead", json!({"key": "hooks", "value": []}), "bad_input"),
        ("lead", json!({"key": "theme", "value": "blue"}), "bad_input"),
        ("plan", json!({"key": "theme", "value": "dark"}), "plan_mode"),
    ] {
        let (failed, answer) = bench.call(caller, DO, json!({"id": "setting.set", "args": args})).await;
        assert!(failed, "{args}");
        assert_eq!(answer["code"], code, "{args}: {answer}");
    }
    assert_eq!(bench.host.windows.lock().expect("windows").len(), asked);
    let (failed, answer) = bench
        .call(
            "lead",
            DO,
            json!({"id": "setting.set", "args": {"key": "open-at-login", "value": true}}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "policy_locked");
    assert_eq!(bench.host.notices.lock().expect("notices").len(), notices);
}

/// An outside client (`nexus app do`) runs the catalog with no session: the person's ownership rules hold, the notice
/// names the client and no transcript gets a row, a window action goes to the window focused last (caller ""), and an
/// action that asks the person first is refused.
#[tokio::test]
async fn an_outside_client_acts_with_no_session_and_its_notice_names_it() {
    let bench = bench();
    let wb = &bench.workbench;
    let pinned = wb
        .run_app_action_outside("nexus CLI", "session.pin", &json!({"session_ids": ["other"]}))
        .expect("pinned");
    let token = pinned["undo"].as_str().expect("an undo token").to_string();
    assert!(wb.record("other").expect("a session").summary.pinned);
    let notices = bench.host.notices.lock().expect("notices").clone();
    assert_eq!(
        notices,
        [crate::app_actions::Notice {
            thread_id: String::new(),
            action: "session.pin".into(),
            text: "The nexus CLI pinned 1 session.".into(),
            undo: Some(token.clone()),
        }]
    );
    for id in ["lead", "other"] {
        assert!(bench.notices(id).is_empty(), "{id}");
    }
    // A session can't take the client's undo; the client can.
    let (failed, _) = bench
        .call("lead", DO, json!({"id": "app.undo", "args": {"token": token}}))
        .await;
    assert!(failed);
    let undone = wb
        .run_app_action_outside("nexus CLI", "app.undo", &json!({"token": token}))
        .expect("undone");
    assert_eq!(undone["result"]["undone"][0]["id"], "session.pin");
    assert!(!wb.record("other").expect("a session").summary.pinned);

    let code = |id: &str, args: Value| {
        wb.run_app_action_outside("script", id, &args)
            .expect_err("refused")
            .code
    };
    use crate::linked::OrchCode;
    assert_eq!(
        code("session.archive", json!({"session_ids": ["foreign"]})),
        OrchCode::NotOwned
    );
    assert_eq!(
        code("session.delete", json!({"session_id": "other"})),
        OrchCode::BadInput
    );
    assert_eq!(code("nope", Value::Null), OrchCode::UnknownAction);
    assert_eq!(code("side_pane.toggle", json!({})), OrchCode::UiUnavailable);
    assert!(wb.record("other").is_ok());

    bench.host.window_open.store(true, std::sync::atomic::Ordering::SeqCst);
    let shown = wb
        .run_app_action_outside("script", "side_pane.toggle", &json!({}))
        .expect("toggled");
    assert!(shown["undo"].is_string());
    assert_eq!(bench.host.windows.lock().expect("windows")[0].caller, "");
    let last = bench
        .host
        .notices
        .lock()
        .expect("notices")
        .last()
        .cloned()
        .expect("a notice");
    assert_eq!(last.text, "“script” showed the side pane.");
    // A read changes nothing: no undo, no notice.
    let count = bench.host.notices.lock().expect("notices").len();
    let listed = wb
        .run_app_action_outside("script", "session.list", &json!({}))
        .expect("listed");
    assert!(listed.get("undo").is_none());
    assert_eq!(bench.host.notices.lock().expect("notices").len(), count);
}

/// The toolset's context budget: at most 300 tokens a session (P0 measured about 4 bytes a token for both agents),
/// whatever the catalog holds. The instructions line also fits the ~250 characters Codex shows its model.
#[test]
fn the_toolset_costs_at_most_300_tokens_and_codex_sees_its_whole_line() {
    let schemas = serde_json::to_string(&definitions()).expect("JSON");
    let bytes = schemas.len() + INSTRUCTIONS.len();
    assert!(
        bytes <= 1_200,
        "the app toolset takes {bytes} bytes, about {} tokens",
        bytes / 4
    );
    assert!(
        INSTRUCTIONS.len() <= 250,
        "Codex shows about 250 characters: {}",
        INSTRUCTIONS.len()
    );
    assert!(INSTRUCTIONS.split_whitespace().count() <= 40);
    // The catalog grows; the tools do not.
    assert_eq!(definitions().len(), 2);
    assert!(
        !schemas.contains("session.archive"),
        "no action is named in the schemas"
    );
}

#[test]
fn the_definitions_name_the_toolset_s_tools_in_order() {
    let names: Vec<String> = definitions()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(names, NAMES);
    assert_eq!(definitions()[0]["annotations"]["readOnlyHint"], true);
}
