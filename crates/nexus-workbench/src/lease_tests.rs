use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::driver::{Out, Protocol, Say};
use crate::event::{ThreadSummary, Usage};
use crate::idle_hold;
use crate::store::{Store, ThreadRecord};
use crate::test_live::test_live;
use crate::{Asked, Config, Emit, Host, Launch, LaunchRequest, Live, ProcessEnd, UpdateActivity};

struct Quiet;

impl Host for Quiet {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { panic!("no agent starts here") })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
}

struct Silent;

impl Protocol for Silent {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }
    fn say_with_seq(&mut self, _: Say, _: Option<i64>) -> Vec<Out> {
        vec![]
    }
    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}

/// Session `t`, whose agent runs and has nothing to do.
fn fixture() -> (Workbench, Arc<Live>) {
    let store = Store::in_memory().expect("a store");
    let project = store.add_project(&std::env::temp_dir(), 1).expect("a project");
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": "t", "projectId": project.id, "title": "Run it", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("a summary");
    store
        .insert_thread(&ThreadRecord {
            summary,
            native_id: "native-t".into(),
            native_started: false,
            scope: "scope".into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("a session");
    let config = Config {
        scope: "scope".into(),
        ..Config::default()
    };
    let wb = Workbench::new(store, Arc::new(Quiet), config).expect("a workbench");
    let (live, _input) = test_live(Silent);
    live.state().initialized = true;
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("t".into(), live.clone());
    (wb, live)
}

fn works(lease: &Lease) -> Vec<Work> {
    lease.claims().iter().map(|claim| claim.work).collect()
}

/// A cloud machine slept under a turn that waited for the person, and the approval expired. The approval is work:
/// it holds the machine, a stop is refused, and the idle reaper keeps the session.
#[test]
fn a_turn_waiting_for_an_approval_holds_the_machine() {
    let (wb, live) = fixture();
    assert!(!wb.lease().held(), "an idle agent holds nothing");
    live.state().pending.insert(
        "r1".into(),
        Asked {
            tool: "Bash".into(),
            input: json!({ "command": "make deploy" }),
            owner: None,
            tool_use_id: None,
            at: now_ms(),
        },
    );
    let lease = wb.lease();
    assert_eq!(works(&lease), vec![Work::Approval]);
    assert_eq!(lease.claims()[0].thread, "t");
    assert!(lease.held_past_setup());
    let refused = wb
        .reserve(Reserve::Sleep)
        .expect_err("a stop would expire the approval");
    // The same claims. The refusal reads the clock again, so its `now` may be a millisecond later.
    assert_eq!(refused.0.claims(), lease.claims());
    assert_eq!(refused.to_string(), "busy: Work still holds this machine (approval).");
    assert_eq!(wb.idle_holds().get("t"), Some(&idle_hold::Hold::Working));
    // The app's keep-awake reads it as its session's turn, as before.
    let holds = wb.holds();
    assert_eq!(holds.len(), 1);
    assert_eq!(
        (holds[0].activity, holds[0].session.as_str()),
        (Activity::Turn, "Run it")
    );
}

/// On a cloud machine, a question to the person holds the machine for the person's answer wait only; after it the
/// machine may sleep, but its session still works: the reaper keeps it, and an update still waits for it. A keep-awake
/// hold holds the machine against a sleep until its end.
#[test]
fn a_question_holds_a_cloud_machine_for_its_answer_wait_and_a_hold_until_its_end() {
    use crate::machine_awake::{HeldBy, MachineAwake, Settings};
    let (wb, live) = fixture();
    let dir = tempfile::tempdir().expect("a folder");
    let awake = Arc::new(MachineAwake::load(&dir.path().join("keep-awake.json")));
    awake
        .set_settings(Settings::with_answer_wait(Some(0)).expect("valid"))
        .expect("saved");
    wb.set_machine_awake(awake.clone());
    let asked = now_ms() - 1;
    live.state().pending.insert(
        "r1".into(),
        Asked {
            tool: "Bash".into(),
            input: json!({ "command": "make deploy" }),
            owner: None,
            tool_use_id: None,
            at: asked,
        },
    );
    let lease = wb.lease();
    assert!(!lease.held(), "the answer wait ran out: {lease:?}");
    assert!(lease.holds("t", Work::is_turn));
    assert_eq!(lease.asking(), vec![("t".to_string(), asked)]);
    assert_eq!(wb.idle_holds().get("t"), Some(&idle_hold::Hold::Working));
    assert!(
        wb.reserve(Reserve::Update).is_err(),
        "an update would expire the question"
    );
    let hold = awake
        .keep_awake(Duration::from_secs(3600), HeldBy::Person, "", "", now_ms())
        .expect("held");
    let lease = wb.lease();
    assert_eq!(lease.held_until(), Some(hold.until));
    assert!(wb.reserve(Reserve::Sleep).is_err());
    awake.release(now_ms()).expect("released");
    assert!(wb.reserve(Reserve::Sleep).is_ok());
}

/// A reservation is granted only on a free machine. It keeps new work out under the lock that admits it, and runs
/// out by itself when no stop comes.
#[test]
fn a_reservation_keeps_new_work_out_until_it_runs_out() {
    let (wb, _live) = fixture();
    wb.reserve(Reserve::Update).expect("nothing holds the machine");
    let refused = UpdateActivity::begin(&wb).err().map(|error| error.to_string());
    assert_eq!(refused.as_deref(), Some(Reserve::Update.refusal()));
    std::thread::sleep(RESERVE_FOR + Duration::from_millis(50));
    let starting = UpdateActivity::begin(&wb).expect("the reservation ran out");
    // Work on its way to an agent holds the machine, so a second stop is refused.
    assert_eq!(works(&wb.lease()), vec![Work::Starting]);
    assert!(wb.reserve(Reserve::Sleep).is_err());
    drop(starting);
    assert!(wb.reserve(Reserve::Sleep).is_ok());
}

/// A cloud machine slept a minute before a scheduled run, so the run waited for a wake. A run holds the machine from
/// [`SCHEDULE_AHEAD`] before its time to [`SCHEDULE_LATE`] past it, and nothing outside that window.
#[test]
fn a_run_due_soon_holds_the_machine_only_within_its_window() {
    let at = 1_000_000_000;
    let (ahead, late) = (SCHEDULE_AHEAD.as_millis() as i64, SCHEDULE_LATE.as_millis() as i64);
    assert_eq!(
        schedule_claim(at, at - ahead - 1),
        None,
        "Gateway wakes it for a run further off"
    );
    let first = schedule_claim(at, at - ahead).expect("the window opens");
    assert_eq!((first.work, first.until), (Work::Schedule, Some(at + late)));
    assert!(
        schedule_claim(at, at + late - 1).is_some(),
        "the tick has not started it yet"
    );
    assert_eq!(
        schedule_claim(at, at + late),
        None,
        "a run that never started lets the machine go"
    );
}

/// A run due soon refuses a sleep, but not a host's replacement: nothing runs yet, and the new host starts it. Only a
/// cloud machine's lease has it: a computer's own sleep is the app's keep-awake setting.
#[test]
fn a_run_due_soon_holds_a_cloud_machine_against_a_sleep_only() {
    use crate::schedules::{ScheduleInput, When};
    let (wb, _live) = fixture();
    let project = wb.projects().expect("projects").remove(0).id;
    let input = ScheduleInput {
        project_id: project,
        title: None,
        prompt: "Triage the new issues".into(),
        agent: crate::event::SessionAgent::Claude,
        model: None,
        permission_mode: crate::event::PermissionMode::AcceptEdits,
        effort: None,
        via: crate::event::Via::Subscription,
        worktree: true,
        when: When::Interval {
            minutes: crate::schedules::when::MIN_INTERVAL_MINUTES,
        },
        enabled: true,
        max_runs_per_day: None,
        catch_up: true,
    };
    wb.save_schedule(None, input, None).expect("saved");
    assert!(!wb.lease().held(), "a computer's run holds nothing");
    let dir = tempfile::tempdir().expect("a folder");
    let awake = crate::machine_awake::MachineAwake::load(&dir.path().join("keep-awake.json"));
    wb.set_machine_awake(Arc::new(awake));
    assert_eq!(works(&wb.lease()), vec![Work::Schedule]);
    assert!(wb.reserve(Reserve::Sleep).is_err());
    assert!(wb.reserve(Reserve::Update).is_ok());
}

/// The machine's setup holds it and refuses a stop. `host_status` leaves it out: the app reads the setup on its own
/// (`wb_cloud_setup`), and replaces the host as soon as the setup ends.
#[test]
fn the_machines_setup_holds_it_and_is_reported_on_its_own() {
    let (wb, _live) = fixture();
    let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let source = running.clone();
    wb.add_lease_source(Box::new(move || {
        source
            .load(std::sync::atomic::Ordering::SeqCst)
            .then(|| Claim::new("", Work::Setup))
    }));
    let lease = wb.lease();
    assert_eq!(works(&lease), vec![Work::Setup]);
    assert!(!lease.held_past_setup());
    assert!(lease.awake_holds().is_empty());
    assert!(wb.reserve(Reserve::Update).is_err());
    running.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(wb.reserve(Reserve::Update).is_ok());
}
