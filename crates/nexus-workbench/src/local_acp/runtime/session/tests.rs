pub mod descriptors;
pub mod leftovers;
pub mod memory;
pub mod recovery;
pub mod timing;

// Each case builds its Tokio runtime when the test harness calls it.
use tokio::main as runtime_test;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc as std_mpsc},
};

use futures::future::BoxFuture;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::time::timeout;

use super::*;
use crate::{
    Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Store,
    acp_profile::{LocalProfile, LocalScope, Profile, ProfileId},
    event::{Decision, ThreadStatus, TurnStatus},
    local_acp::SessionIdentity,
    store::custom::{CustomEventBody, CustomThreadStatus},
};

const SCOPE: &str = "offline|personal";

fn peer_path(load: bool) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/acp")
        .join(if load { "load" } else { "fresh" })
}

fn alive(pid: u64) -> bool {
    let pid = i32::try_from(pid).expect("a process ID fits in pid_t");
    assert!(pid > 0, "the peer must report a positive process ID");
    match nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None) {
        Ok(()) | Err(nix::errno::Errno::EPERM) => true,
        Err(nix::errno::Errno::ESRCH) => false,
        Err(error) => panic!("could not check process {pid}: {error}"),
    }
}

impl Workbench {
    async fn start_local_acp_fixture(
        &self,
        request: StartLocal<'_>,
        profiles: &mut Profiles,
        cwd: &Path,
    ) -> Result<LocalProcess> {
        // Pass the fixture policy for this launch only. Leave the Desktop policy untouched.
        let setup: super::super::launch_setup::PreparedLaunch = (|| Ok(()), None);
        super::launch(self, request, profiles, cwd, std::future::ready(Ok(setup))).await
    }
}

struct FakeDesktop(
    Mutex<Option<LocalScope>>,
    Mutex<Option<OwnerGate>>,
    Mutex<Option<OwnerGate>>,
    Mutex<&'static str>,
);

struct OwnerGate {
    skip: usize,
    entered: tokio::sync::oneshot::Sender<()>,
    release: std_mpsc::Receiver<()>,
}

impl FakeDesktop {
    fn with_owner_after(&self, slot: &Mutex<Option<OwnerGate>>, f: &mut dyn FnMut(&str, LocalScope)) -> Result<()> {
        let gate = {
            let mut slot = slot.lock().expect("fake owner gate");
            match slot.as_mut() {
                Some(gate) if gate.skip > 0 => {
                    gate.skip -= 1;
                    None
                }
                _ => slot.take(),
            }
        };
        if let Some(gate) = gate {
            gate.entered.send(()).expect("signal the blocked owner check");
            gate.release
                .recv_timeout(Duration::from_secs(5))
                .expect("release the owner check");
        }
        let owner = self.0.lock().expect("fake owner lock");
        f(*self.3.lock().expect("fake scope"), owner.ok_or("Account unavailable")?);
        Ok(())
    }
}

impl Host for FakeDesktop {
    fn with_local_acp_owner(&self, f: &mut dyn FnMut(&str, LocalScope)) -> Result<()> {
        self.with_owner_after(&self.1, f)
    }

    fn with_local_acp_publication(&self, publish: &mut dyn FnMut(&str, LocalScope)) -> Result<()> {
        self.with_owner_after(&self.2, publish)
    }

    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        panic!("custom session reached built-in launch")
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        panic!("custom session reached Gateway")
    }

    fn price(&self, _: &str, _: &crate::event::Usage) -> Option<f64> {
        panic!("custom session reached pricing")
    }

    fn ensure_prices(&self) -> BoxFuture<'static, ()> {
        panic!("custom session refreshed prices")
    }

    fn allows_live_plan_usage(&self) -> bool {
        panic!("custom session consulted plan usage")
    }

    fn emit(&self, _: Emit) {
        panic!("custom session reached the shared event path")
    }
}

struct Fixture {
    dir: TempDir,
    host: Arc<FakeDesktop>,
    owner: LocalScope,
    values: BTreeMap<String, String>,
    id: ProfileId,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::acp_profile::test_registry_directory().expect("peer working folder");
        let owner = LocalScope {
            user: Uuid::new_v4(),
            installation: Uuid::new_v4(),
        };
        let trace = dir
            .path()
            .join("peer.jsonl")
            .to_str()
            .expect("UTF-8 trace path")
            .to_owned();
        Self {
            dir,
            host: Arc::new(FakeDesktop(
                Mutex::new(Some(owner)),
                Mutex::new(None),
                Mutex::new(None),
                Mutex::new(SCOPE),
            )),
            owner,
            id: ProfileId::generate(),
            values: [("ACP_TRACE".into(), trace), ("ACP_SAMPLE".into(), "allowed".into())].into(),
        }
    }

    fn store_path(&self) -> PathBuf {
        self.dir.path().join("history.db")
    }

    fn workbench(&self) -> Workbench {
        self.workbench_with_memory(None)
    }

    fn workbench_with_memory(&self, memory: Option<nexus_agent_memory::Store>) -> Workbench {
        Workbench::new(
            Store::open(&self.store_path()).expect("open fixture history"),
            self.host.clone(),
            Config {
                scope: SCOPE.into(),
                memory,
                reviews: Some(self.dir.path().join("reviews")),
                interrupt_grace: Duration::from_millis(100),
                ..Config::default()
            },
        )
        .expect("start fixture workbench")
    }

    fn registry(&self) -> Profiles {
        Profiles::open(&self.dir.path().join("approvals.db"), SCOPE, self.owner, |_, _| {
            self.values.clone()
        })
        .expect("open fixture approvals")
    }

    fn approve(&self, load: bool) {
        self.approve_profile(load, None);
    }

    fn approve_profile(&self, load: bool, tools: Option<&[&str]>) {
        let args: &[_] = if load { &["--stdio"] } else { &[] };
        self.approve_command(&peer_path(load), args, tools);
    }

    fn approve_command(&self, command: &Path, args: &[&str], tools: Option<&[&str]>) {
        let mut declaration = json!({
                "version": 1, "protocol": "acp", "name": "Offline peer",
                "command": command, "env": self.values.keys().collect::<Vec<_>>(),
                "args": args,
        });
        if let Some(groups) = tools {
            declaration["nexusTools"] = json!({"enabled": true, "groups": groups});
        }
        let profile = Profile::parse(&declaration.to_string()).expect("parse fake peer profile");
        let mut profiles = self.registry();
        profiles
            .insert(
                self.id,
                self.owner,
                LocalProfile::new(profile, self.values.clone()).expect("supply fixture environment"),
            )
            .expect("save fixture profile");
        let review = profiles.review(self.id, self.owner).expect("review fixture profile");
        profiles
            .approve(self.id, self.owner, review)
            .expect("approve fixture profile");
    }

    async fn fresh(&self, wb: &Workbench) -> LocalProcess {
        self.try_fresh(wb).await.expect("launch fixture peer")
    }

    async fn try_fresh(&self, wb: &Workbench) -> Result<LocalProcess> {
        self.try_fresh_in(wb, "fixture").await
    }

    async fn try_fresh_in(&self, wb: &Workbench, project_id: &str) -> Result<LocalProcess> {
        self.try_fresh_at(wb, project_id, self.dir.path()).await
    }

    async fn try_fresh_at(&self, wb: &Workbench, project_id: &str, cwd: &Path) -> Result<LocalProcess> {
        let mut profiles = self.registry();
        let selection = wb
            .custom_acp_history()
            .select(SessionIdentity::Acp(self.id), &mut profiles)
            .expect("select fixture approval");
        wb.start_local_acp_fixture(
            StartLocal::Fresh {
                selection,
                project_id,
                title: "Offline",
            },
            &mut profiles,
            cwd,
        )
        .await
    }

    fn pause_owner_check(&self, skip: usize) -> (tokio::sync::oneshot::Receiver<()>, std_mpsc::Sender<()>) {
        Self::pause_gate(&self.host.1, skip)
    }

    fn pause_publication(&self, skip: usize) -> (tokio::sync::oneshot::Receiver<()>, std_mpsc::Sender<()>) {
        Self::pause_gate(&self.host.2, skip)
    }

    fn pause_gate(
        gate: &Mutex<Option<OwnerGate>>,
        skip: usize,
    ) -> (tokio::sync::oneshot::Receiver<()>, std_mpsc::Sender<()>) {
        let (entered, wait) = tokio::sync::oneshot::channel();
        let (release, blocked) = std_mpsc::channel();
        *gate.lock().expect("install an owner gate") = Some(OwnerGate {
            skip,
            entered,
            release: blocked,
        });
        (wait, release)
    }

    fn trace(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.values["ACP_TRACE"])
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("decode complete peer trace record"))
            .collect()
    }
}

async fn event(process: &mut LocalProcess, filter: impl Fn(&LocalEvent) -> bool) -> LocalEvent {
    timeout(Duration::from_secs(10), async {
        loop {
            let event = process
                .events()
                .recv()
                .await
                .expect("receive an event before the peer closes");
            if filter(&event) {
                return event;
            }
        }
    })
    .await
    .expect("local ACP event before deadline")
}

async fn ready(process: &mut LocalProcess) {
    event(
        process,
        |event| matches!(event, LocalEvent::Ready { native_id, .. } if native_id == "sample"),
    )
    .await;
}

async fn ask(process: &mut LocalProcess) -> String {
    let ask = event(process, |event| {
        matches!(
            event,
            LocalEvent::Recorded {
                event: WbEvent::Approval { .. },
                ..
            }
        )
    })
    .await;
    let LocalEvent::Recorded {
        event: WbEvent::Approval { request_id, .. },
        ..
    } = ask
    else {
        unreachable!()
    };
    request_id
}

async fn turn(process: &mut LocalProcess, status: TurnStatus) {
    event(process, |event| {
        matches!(event, LocalEvent::Recorded {
        event: WbEvent::TurnEnd { cost_usd: None, status: actual, .. }, .. } if *actual == status)
    })
    .await;
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_streams_unpriced_turns_and_resumes_after_restart() {
    let fixture = Fixture::new();
    fixture.approve(true);
    let id = {
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        for script in ["missing", "partial", "complete"] {
            process.prompt(script.into()).expect("queue usage fixture prompt");
            event(
                &mut process,
                |event| matches!(event, LocalEvent::Delta { text, .. } if text.starts_with("First")),
            )
            .await;
            let request = ask(&mut process).await;
            process.decide(request, true).expect("allow the fixture tool once");
            event(&mut process, |event| {
                matches!(
                    event,
                    LocalEvent::Recorded {
                        event: WbEvent::ToolResult { is_error: false, .. },
                        ..
                    }
                )
            })
            .await;
            turn(&mut process, TurnStatus::Completed).await;
        }
        process.stop().await.expect("stop the load-capable peer");
        process.id().to_owned()
    };

    // Corrupt only the timestamp. The event body and sequence remain readable.
    rusqlite::Connection::open(fixture.store_path())
        .expect("open history for timestamp mutation")
        .execute(
            "update custom_events set at='damaged' where thread_id=?1 and seq=(
                select min(seq) from custom_events where thread_id=?1 and json_extract(body,'$.kind')='turnStart'
            )",
            [&id],
        )
        .expect("damage one timestamp only");
    let wb = fixture.workbench();
    let history = wb.custom_acp_history();
    let events = history.events(&id).expect("reopen custom history");
    let damaged = events
        .iter()
        .find(|event| event.at.is_none())
        .expect("damaged timestamp");
    assert!(matches!(&damaged.body, CustomEventBody::Event(event) if matches!(**event, WbEvent::TurnStart { .. })));
    let mut unpriced = 0;
    let mut texts = Vec::new();
    for event in &events {
        if let CustomEventBody::Event(event) = &event.body {
            match &**event {
                WbEvent::TurnEnd { cost_usd, .. } => {
                    assert_eq!(*cost_usd, None);
                    unpriced += 1;
                }
                WbEvent::Usage { .. } => panic!("ACP usage was saved"),
                WbEvent::Text { text, .. } => texts.push(text.as_str()),
                _ => {}
            }
        }
    }
    assert_eq!(unpriced, 3);
    assert_eq!(texts, ["First second"; 3]);
    let mut resumed = wb
        .start_local_acp_fixture(
            StartLocal::Resume { id: &id },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
        .await
        .expect("launch the saved native conversation");
    ready(&mut resumed).await;
    assert_eq!(
        history.events(&id).expect("read history after load").len(),
        events.len(),
        "load replay reached history"
    );
    resumed.stop().await.expect("stop the resumed process");
    let trace = fixture.trace();
    assert!(trace.iter().any(|record| record["method"] == "session/load"));
    for record in trace.iter().filter_map(|record| record["env"].as_object()) {
        assert_eq!(record["ACP_SAMPLE"], true);
        assert_eq!(record["NEXUS_SESSION_ID"], true);
        assert!(
            record
                .iter()
                .filter(|(name, _)| !matches!(name.as_str(), "ACP_SAMPLE" | "NEXUS_SESSION_ID"))
                .all(|(_, value)| value == false)
        );
    }
    assert!(trace.iter().filter(|record| record["env"].is_object()).count() >= 2);
    fixture
        .registry()
        .revoke(fixture.id, fixture.owner)
        .expect("revoke the saved approval");
    assert!(
        wb.start_local_acp_fixture(
            StartLocal::Resume { id: &id },
            &mut fixture.registry(),
            fixture.dir.path()
        )
        .await
        .is_err()
    );
    assert_eq!(
        history.events(&id).expect("read history after revocation").len(),
        events.len()
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_cancels_pending_approval_then_runs_the_queued_turn() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    assert!(process.decide("acp-approval-2".into(), true).is_err());
    process.prompt("missing".into()).expect("queue the first prompt");
    let cancelled = ask(&mut process).await;
    process
        .decide(cancelled.clone(), true)
        .expect("reserve the published approval");
    assert!(process.decide(cancelled.clone(), true).is_err());
    process
        .prompt("complete".into())
        .expect("queue a follow-up while approval is pending");
    process.interrupt().expect("cancel the active turn");
    assert!(process.decide(cancelled.clone(), true).is_err());
    event(&mut process, |event| {
        matches!(
            event,
            LocalEvent::Recorded {
                event: WbEvent::ApprovalResolved {
                    decision: Decision::Expired,
                    ..
                },
                ..
            }
        )
    })
    .await;
    turn(&mut process, TurnStatus::Interrupted).await;
    let request = ask(&mut process).await;
    assert_ne!(request, cancelled);
    assert!(process.decide(cancelled, true).is_err());
    process
        .decide(request.clone(), false)
        .expect("reject the queued turn's tool");
    assert!(process.decide(request, true).is_err());
    turn(&mut process, TurnStatus::Completed).await;
    let history = wb.custom_acp_history();
    assert_eq!(
        history.threads().expect("read live custom session")[0].status,
        CustomThreadStatus::Known(ThreadStatus::Idle)
    );
    process.stop().await.expect("stop the fresh-only peer");
    assert_eq!(
        fixture
            .trace()
            .iter()
            .filter_map(|row| row["decision"].as_str())
            .collect::<Vec<_>>(),
        ["reject"]
    );
    let mut resumed = wb
        .start_local_acp_fixture(
            StartLocal::Resume { id: process.id() },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
        .await
        .expect("negotiate resume with the fresh-only peer");
    assert!(resumed.wait().await.is_err());
    assert!(!fixture.trace().iter().any(|row| row["method"] == "session/load"));
    assert!(
        !history
            .events(process.id())
            .expect("read original history after refusal")
            .is_empty()
    );
    assert!(matches!(
        resumed.events().try_recv(),
        Ok(LocalEvent::Recorded {
            event: WbEvent::Error { .. },
            ..
        })
    ));
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_drains_a_stuck_turn_and_its_descendant() {
    let fixture = Fixture::new();
    fixture.approve(true);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("descendant".into())
        .expect("queue the descendant fixture");
    event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
    let pid = fixture
        .trace()
        .iter()
        .find_map(|row| row["descendant"].as_u64())
        .expect("find the traced child PID");
    process.interrupt().expect("interrupt the unresponsive peer");
    assert!(
        timeout(Duration::from_secs(8), process.wait())
            .await
            .expect("wait for group escalation")
            .is_err()
    );
    timeout(Duration::from_secs(8), async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the descendant PID must disappear");
    let trace = fixture.trace();
    assert!(!trace.iter().any(|row| row["orphaned"] == true));
    assert!(process.prompt("must not run".into()).is_err());
    assert_eq!(
        wb.custom_acp_history()
            .threads()
            .expect("read status after process termination")[0]
            .status,
        CustomThreadStatus::Known(ThreadStatus::Interrupted)
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_account_switch_during_startup_drains_before_the_next_claim() {
    let mut fixture = Fixture::new();
    fixture.values.insert(
        "ACP_OPEN_GATE".into(),
        fixture
            .dir
            .path()
            .join("open")
            .to_str()
            .expect("UTF-8 startup gate path")
            .into(),
    );
    fixture.approve(true);
    let wb = fixture.workbench();
    let first = fixture.fresh(&wb).await;
    timeout(Duration::from_secs(5), async {
        while !fixture.trace().iter().any(|row| row["method"] == "initialize") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("observe initialize before switching accounts");
    *fixture.host.0.lock().expect("withdraw account during startup") = None;
    wb.drain_local_acp().await;
    first.wait().await.expect("finish the interrupted startup");
    *fixture.host.0.lock().expect("switch to a different owner") = Some(LocalScope {
        user: Uuid::new_v4(),
        ..fixture.owner
    });
    assert!(
        wb.custom_acp_history()
            .threads()
            .expect("read the second owner's history")
            .is_empty()
    );
    *fixture.host.0.lock().expect("restore the original owner") = Some(fixture.owner);
    std::fs::write(&fixture.values["ACP_OPEN_GATE"], "").expect("release the fixture's initialize response");
    let id = first.id();
    assert_eq!(
        wb.custom_acp_history().threads().expect("read startup outcome")[0].status,
        CustomThreadStatus::Known(ThreadStatus::Interrupted)
    );
    assert!(
        wb.start_local_acp_fixture(StartLocal::Resume { id }, &mut fixture.registry(), fixture.dir.path())
            .await
            .is_err()
    );
    let mut next = fixture.fresh(&wb).await;
    ready(&mut next).await;
    assert_ne!(next.id(), id);
    next.prompt("parallel-approval".into())
        .expect("queue a turn before withdrawing the owner");
    let requests = [ask(&mut next).await, ask(&mut next).await];
    *fixture.host.0.lock().expect("withdraw owner with an approval pending") = None;
    assert!(wb.custom_acp_history().events(next.id()).is_err());
    wb.drain_local_acp().await;
    next.wait().await.expect("drain the pending approvals");
    *fixture.host.0.lock().expect("switch to a distinct account") = Some(LocalScope {
        user: Uuid::new_v4(),
        ..fixture.owner
    });
    assert!(wb.custom_acp_history().events(next.id()).is_err());
    drop(wb);
    *fixture.host.0.lock().expect("restore owner after draining the process") = Some(fixture.owner);
    let wb = fixture.workbench();
    assert_interrupted(&wb, next.id(), &["First second"], &requests, None);
    let mut next_claim = wb
        .start_local_acp_fixture(
            StartLocal::Resume { id: next.id() },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
        .await
        .expect("claim the original native ID after draining");
    ready(&mut next_claim).await;
    next_claim.stop().await.expect("end the new claim");
}

fn assert_interrupted(wb: &Workbench, id: &str, expected_texts: &[&str], requests: &[String], error: Option<&str>) {
    let history = wb.custom_acp_history();
    let events = history.events(id).expect("read closed turn");
    let mut expired = HashSet::new();
    let mut texts = Vec::new();
    let mut turns = 0;
    for row in &events {
        let CustomEventBody::Event(event) = &row.body else {
            panic!("event gap during cleanup")
        };
        match event.as_ref() {
            WbEvent::Text { text: saved, .. } => {
                texts.push(saved.as_str());
            }
            WbEvent::ApprovalResolved {
                request_id,
                decision: Decision::Expired,
                ..
            } => {
                assert!(expired.insert(request_id));
            }
            WbEvent::TurnEnd {
                status,
                cost_usd,
                error: actual,
                ..
            } => {
                assert_eq!(expired, requests.iter().collect());
                assert_eq!(texts, expected_texts);
                assert_eq!(*status, TurnStatus::Interrupted);
                assert_eq!(*cost_usd, None);
                assert_eq!(actual.as_deref(), error);
                turns += 1;
            }
            _ => {}
        }
    }
    assert_eq!(texts, expected_texts);
    assert_eq!(turns, 1);
    let thread = history
        .threads()
        .expect("read thread after cleanup")
        .into_iter()
        .find(|thread| thread.id == id)
        .expect("original owner sees the thread");
    assert_eq!(thread.status, CustomThreadStatus::Known(ThreadStatus::Interrupted));
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_reopens_partial_text_after_stop_exit_or_oversized_input() {
    for script in ["ignore-cancel", "exit", "oversized"] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process.prompt(script.into()).expect("queue partial-output script");
        event(
            &mut process,
            |event| matches!(event, LocalEvent::Delta { text, .. } if text == "First "),
        )
        .await;
        let result = if script == "ignore-cancel" {
            process.stop().await
        } else {
            timeout(Duration::from_secs(5), process.wait())
                .await
                .expect("terminate without waiting for more stdout")
        };
        let error = match script {
            "ignore-cancel" => {
                result.expect("stop the peer");
                None
            }
            "exit" => Some(result.expect_err("an early exit interrupts the turn")),
            _ => {
                let error = result.expect_err("oversized input interrupts the turn");
                assert!(error.contains("longer than 1048576 bytes"));
                Some(error)
            }
        };
        drop(wb);
        assert_interrupted(&fixture.workbench(), process.id(), &["First "], &[], error.as_deref());
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_prompt_admission_reports_saturation_without_losing_queued_turns() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process.prompt("first".into()).expect("admit first prompt");
    let first = ask(&mut process).await;
    let expected: Vec<_> = std::iter::once("first".to_string())
        .chain((0..32).map(|i| format!("queued {i}")))
        .collect();
    for text in &expected[1..] {
        process.prompt(text.clone()).expect("admit pending prompt");
    }
    assert_eq!(
        process.prompt("overflow".into()).expect_err("queue is full"),
        "The local ACP input queue is full."
    );
    process
        .decide(first, false)
        .expect("decide while all prompt slots are full");
    turn(&mut process, TurnStatus::Completed).await;
    for _ in &expected[1..] {
        let request = ask(&mut process).await;
        process.decide(request, false).expect("finish the queued turn");
        turn(&mut process, TurnStatus::Completed).await;
    }
    process.stop().await.expect("stop after all accepted turns");
    let actual: Vec<_> = wb
        .custom_acp_history()
        .events(process.id())
        .expect("read user turns")
        .into_iter()
        .filter_map(|event| match event.body {
            CustomEventBody::Event(event) => match *event {
                WbEvent::User { text, .. } => Some(text),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(actual, expected);
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_reports_startup_exit_without_child_stderr() {
    let mut fixture = Fixture::new();
    fixture.values.insert("ACP_REFUSE_OPEN".into(), "1".into());
    fixture.approve(false);
    let wb = fixture.workbench();
    let process = fixture.fresh(&wb).await;
    let error = timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("failed startup exits promptly")
        .expect_err("startup exited before the session opened");
    assert!(error.contains("before opening a session"));
    assert!(!error.contains("synthetic private stderr"));
    let events = wb
        .custom_acp_history()
        .events(process.id())
        .expect("read the startup failure");
    assert!(
        events
            .iter()
            .any(|row| matches!(&row.body, CustomEventBody::Event(event)
        if matches!(event.as_ref(), WbEvent::Error { text, detail: None } if text == &error)))
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_reopens_expired_approvals_after_signout_or_shutdown() {
    for signout in [true, false] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process
            .prompt("parallel-approval".into())
            .expect("queue a turn with two approvals");
        let requests = [ask(&mut process).await, ask(&mut process).await];
        if signout {
            *fixture.host.0.lock().expect("sign out") = None;
            assert!(wb.custom_acp_history().threads().is_err());
            wb.drain_local_acp().await;
            process.wait().await.expect("drain after sign-out");
            assert!(process.events().try_recv().is_err(), "no live rows after sign-out");
            assert!(wb.custom_acp_history().events(process.id()).is_err());
            *fixture.host.0.lock().expect("sign back in") = Some(fixture.owner);
        } else {
            process.stop().await.expect("shut down with two approvals pending");
            turn(&mut process, TurnStatus::Interrupted).await;
        }
        drop(wb);
        assert_interrupted(&fixture.workbench(), process.id(), &["First second"], &requests, None);
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_rejects_approval_when_stdout_closes_before_the_peer_exits() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process.prompt("close-output".into()).expect("queue the stdout closure");
    let request = ask(&mut process).await;

    std::fs::write(fixture.dir.path().join("release-output"), "").expect("allow the peer to close stdout");
    let pid = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(pid) = fixture.trace().iter().find_map(|row| row["stdout_closed"].as_u64()) {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peer closes stdout while alive");
    timeout(Duration::from_secs(1), process.control.decisions.closed())
        .await
        .expect("close decision admission on EOF");
    assert!(alive(pid), "admission closed before process termination");
    assert!(process.decide(request.clone(), true).is_err());
    assert!(process.prompt("must not run".into()).is_err());

    let error = timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("bounded cleanup after EOF")
        .expect_err("stdout closed while the agent remained alive");
    assert!(error.contains("closed its output"), "{error}");
    assert!(!alive(pid));
    let trace = fixture.trace();
    assert!(
        !trace
            .iter()
            .any(|row| row["method"] == "reply" || row["decision"] == "allow")
    );
    drop(wb);
    let reopened = fixture.workbench();
    assert_interrupted(&reopened, process.id(), &["First second"], &[request], Some(&error));
    let saved = reopened
        .custom_acp_history()
        .events(process.id())
        .expect("read the expired approval");
    assert!(
        !saved.iter().any(|row| matches!(&row.body, CustomEventBody::Event(event)
        if matches!(event.as_ref(), WbEvent::ApprovalResolved { decision: Decision::Allow, .. })))
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_stops_when_late_output_meets_a_withdrawn_owner() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("late-approval".into())
        .expect("queue late-output fixture");
    let request = ask(&mut process).await;

    *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
    // Model a withdrawal before the explicit drain can reach this process.
    std::fs::write(fixture.dir.path().join("release-output"), "").expect("release late output");
    timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("bounded cleanup")
        .expect("owner withdrawal stops the turn without a launch error");
    wb.drain_local_acp().await;
    *fixture.host.0.lock().expect("restore the fixture owner") = Some(fixture.owner);
    drop(wb);

    let reopened = fixture.workbench();
    assert_interrupted(&reopened, process.id(), &["First second", " late"], &[request], None);
    let saved = reopened
        .custom_acp_history()
        .events(process.id())
        .expect("reopen the original history");
    assert_eq!(
        saved
            .iter()
            .filter(|row| matches!(&row.body, CustomEventBody::Event(event)
        if matches!(event.as_ref(), WbEvent::Approval { .. })))
            .count(),
        1
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_keeps_genuine_store_failures_visible() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    rusqlite::Connection::open(fixture.store_path())
        .expect("open the fixture database")
        .execute_batch(
            "create trigger fail_tool before insert on custom_events when json_extract(new.body, '$.kind')='tool'
         begin select raise(abort,'fixture storage failure'); end;",
        )
        .expect("inject failure during normal history writes");
    process
        .prompt("complete".into())
        .expect("queue a turn that records a tool");
    let error = timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("stop after the database error")
        .expect_err("storage failures are visible");
    assert!(error.contains("fixture storage failure"), "{error}");
    drop(wb);
    let reopened = fixture.workbench();
    assert_interrupted(&reopened, process.id(), &["First second"], &[], Some(&error));
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_keeps_final_unterminated_text_without_accepting_final_approvals() {
    for (prompt, expected) in [("final-text", "First last"), ("final-approval", "First second")] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process.prompt(prompt.into()).expect("queue the final frame script");

        let error = timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("bounded cleanup after EOF")
            .expect_err("stdout closed while the agent remained alive");
        assert!(error.contains("closed its output"), "{error}");
        assert!(fixture.trace().iter().any(|row| row["stdout_closed"].is_u64()));
        assert!(!fixture.trace().iter().any(|row| row["method"] == "reply"));
        drop(wb);

        let reopened = fixture.workbench();
        assert_interrupted(&reopened, process.id(), &[expected], &[], Some(&error));
        assert!(
            !reopened
                .custom_acp_history()
                .events(process.id())
                .expect("read saved history")
                .iter()
                .any(|row| matches!(&row.body, CustomEventBody::Event(event)
            if matches!(event.as_ref(), WbEvent::Approval { .. })))
        );
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_processes_prompts_and_decisions_while_peer_floods_output() {
    let mut fixture = Fixture::new();
    fixture.values.insert("ACP_FLOOD_OUTPUT".into(), "1".into());
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    timeout(Duration::from_secs(5), async {
        while !fixture.trace().iter().any(|row| row["flood_started"] == true) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peer starts continuous output");

    process
        .prompt("missing".into())
        .expect("admit a prompt during the flood");
    let request = ask(&mut process).await;
    process.decide(request, true).expect("admit a vote during the flood");
    turn(&mut process, TurnStatus::Completed).await;
    process.stop().await.expect("stop the continuously emitting peer");
    assert!(fixture.trace().iter().any(|row| row["decision"] == "allow"));
}

#[runtime_test(flavor = "multi_thread", worker_threads = 2)]
pub async fn runtime_revokes_an_admitted_allow_before_the_reply_is_complete() {
    for (withdraw, owner_checks) in [(false, 0), (true, 0), (false, 1), (true, 1)] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process.prompt("missing".into()).expect("start the permission turn");
        let request = ask(&mut process).await;
        let (entered, release) = fixture.pause_owner_check(owner_checks);
        process
            .decide(request.clone(), true)
            .expect("reserve the published approval");
        timeout(Duration::from_secs(5), entered)
            .await
            .expect("reach the dispatch gate")
            .expect("signal the dispatch gate");

        if withdraw {
            wb.request_stop_local_acp();
            *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
        } else {
            process.control.request_stop();
        }
        release.send(()).expect("allow the authorized pipe poll to proceed");
        timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("bounded shutdown")
            .expect("revocation shuts down normally");
        wb.drain_local_acp().await;
        *fixture.host.0.lock().expect("restore the fixture owner") = Some(fixture.owner);
        assert!(!fixture.trace().iter().any(|row| row["decision"] == "allow"));
        drop(wb);

        let reopened = fixture.workbench();
        assert_interrupted(
            &reopened,
            process.id(),
            &["First second"],
            std::slice::from_ref(&request),
            None,
        );
        assert_eq!(
            saved_approval_outcomes(&reopened, process.id(), &request),
            [Decision::Expired]
        );
    }
}

#[runtime_test(flavor = "multi_thread", worker_threads = 2)]
pub async fn runtime_preserves_a_dispatched_allow_after_owner_withdrawal() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process.prompt("missing".into()).expect("start the permission turn");
    let request = ask(&mut process).await;
    let (entered, release) = fixture.pause_publication(0);
    process.decide(request.clone(), true).expect("reserve the approval");
    timeout(Duration::from_secs(5), entered)
        .await
        .expect("dispatched reply reached history")
        .expect("signal the history publication gate");
    // The publication gate deliberately blocks a runtime worker. Poll the peer without its timer.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !fixture.trace().iter().any(|row| row["decision"] == "allow") {
        assert!(
            std::time::Instant::now() < deadline,
            "the peer must receive the full reply before withdrawal"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    wb.request_stop_local_acp();
    *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
    release.send(()).expect("let the stale publication attempt finish");
    timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("bounded shutdown")
        .expect("owner withdrawal shuts down normally");
    assert!(!std::iter::from_fn(|| process.events().try_recv().ok()).any(|event| {
        matches!(
            event,
            LocalEvent::Recorded {
                event: WbEvent::ApprovalResolved { .. },
                ..
            }
        )
    }));
    *fixture.host.0.lock().expect("restore the fixture owner") = Some(fixture.owner);
    drop(wb);

    let reopened = fixture.workbench();
    assert_eq!(
        saved_approval_outcomes(&reopened, process.id(), &request),
        [Decision::Allow]
    );
}

fn saved_approval_outcomes(wb: &Workbench, id: &str, request: &str) -> Vec<Decision> {
    wb.custom_acp_history()
        .events(id)
        .expect("read reopened approval history")
        .into_iter()
        .filter_map(|row| {
            let CustomEventBody::Event(event) = row.body else {
                return None;
            };
            match *event {
                WbEvent::ApprovalResolved {
                    request_id, decision, ..
                } if request_id == request => Some(decision),
                _ => None,
            }
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn peer_is_zombie(pid: u64) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .expect("inspect the unreaped offline peer")
        .rsplit_once(") ")
        .is_some_and(|(_, state)| state.starts_with("Z "))
}

#[cfg(target_os = "macos")]
fn peer_is_zombie(pid: u64) -> bool {
    let state = process::command("/bin/ps")
        .args(["-o", "state=", "-p", &pid.to_string()])
        .output()
        .expect("inspect the unreaped offline peer");
    assert!(state.status.success(), "{state:?}");
    state.stdout.trim_ascii_start().starts_with(b"Z")
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_drains_text_after_observed_exit_without_answering_buffered_permissions() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process.prompt("exit-drain".into()).expect("start the exit drain turn");
    let request = ask(&mut process).await;
    let pid = fixture.trace()[0]["pid"].as_u64().expect("trace the peer pid");
    std::fs::write(fixture.dir.path().join("release-output"), "").expect("release exit frames");

    // On this current-thread runtime, the actor cannot read another line or reap the peer
    // until the test yields. Wait for the peer to become a zombie with its output buffered.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if peer_is_zombie(pid) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "peer did not exit");
        std::thread::sleep(Duration::from_millis(5));
    }
    let error = timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("drain the exited process")
        .expect_err("show the peer exit code");
    assert!(error.contains("exit status: 23"), "{error}");
    drop(wb);

    let reopened = fixture.workbench();
    assert_interrupted(
        &reopened,
        process.id(),
        &["First second", " after exit"],
        &[request],
        Some(&error),
    );
    let events = reopened
        .custom_acp_history()
        .events(process.id())
        .expect("reopen the exit drain history");
    assert_eq!(
        events
            .iter()
            .filter(|row| matches!(&row.body,
        CustomEventBody::Event(event) if matches!(event.as_ref(), WbEvent::Approval { .. })))
            .count(),
        1
    );
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_drains_remaining_text_when_a_reply_gets_broken_pipe_before_exit() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("broken-input".into())
        .expect("start the reverse exit order turn");
    let request = ask(&mut process).await;
    let pid = fixture.trace()[0]["pid"].as_u64().expect("trace the peer pid");
    std::fs::write(fixture.dir.path().join("release-output"), "").expect("close stdin before writing output");

    timeout(Duration::from_secs(1), process.control.decisions.closed())
        .await
        .expect("broken pipe closes admission before the peer exits");
    assert!(alive(pid), "the peer is still alive");
    assert!(process.decide(request.clone(), true).is_err());
    std::fs::write(fixture.dir.path().join("release-exit"), "").expect("release the peer exit");
    let error = timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("bounded drain after broken pipe")
        .expect_err("show the peer exit code");
    assert!(error.contains("exit status: 24"), "{error}");
    drop(wb);

    let reopened = fixture.workbench();
    assert_interrupted(
        &reopened,
        process.id(),
        &["First second", " after input closed"],
        &[request],
        Some(&error),
    );
}

#[runtime_test(flavor = "multi_thread", worker_threads = 2)]
pub async fn runtime_recovers_a_delivered_decision_only_when_shutdown_can_commit() {
    for (recoverable, withdraw) in [(true, false), (true, true), (false, false)] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process.prompt("missing".into()).expect("start the permission turn");
        let request = ask(&mut process).await;
        let mut db = rusqlite::Connection::open(fixture.store_path()).expect("open the offline history fixture");
        let condition = if recoverable {
            "and (select status from custom_threads where id = new.thread_id) != 'interrupted'"
        } else {
            ""
        };
        db.execute_batch(&format!(
            "create trigger fail_dispatched_approval before insert on custom_events
             when json_extract(new.body, '$.kind') = 'approvalResolved'
               and json_extract(new.body, '$.decision') = 'allow' {condition}
             begin select raise(abort, 'fixture approval storage failure'); end;"
        ))
        .expect("inject post-wire storage failure");
        let lock = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("hold the history writer before dispatch");
        process.decide(request.clone(), true).expect("reserve the approval");
        timeout(Duration::from_secs(3), async {
            while !fixture.trace().iter().any(|row| row["decision"] == "allow") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the peer receives Allow before storage can proceed");
        if withdraw {
            wb.request_stop_local_acp();
            *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
        }
        lock.commit().expect("let history reach the injected failure");

        let error = timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("bounded cleanup after a storage failure")
            .expect_err("report the original history failure");
        assert!(error.contains("fixture approval storage failure"), "{error}");
        let published = std::iter::from_fn(|| process.events().try_recv().ok())
            .filter_map(|event| match event {
                LocalEvent::Recorded {
                    seq,
                    event:
                        WbEvent::ApprovalResolved {
                            request_id, decision, ..
                        },
                } if request_id == request => Some((seq, decision)),
                _ => None,
            })
            .collect::<Vec<_>>();
        *fixture.host.0.lock().expect("restore the fixture owner") = Some(fixture.owner);
        drop(wb);

        let reopened = fixture.workbench();
        let events = reopened
            .custom_acp_history()
            .events(process.id())
            .expect("reopen history after a failed write");
        if recoverable {
            assert_interrupted(&reopened, process.id(), &["First second"], &[], Some(&error));
            let outcomes = events
                .iter()
                .filter_map(|row| match &row.body {
                    CustomEventBody::Event(event) => match event.as_ref() {
                        WbEvent::ApprovalResolved {
                            request_id, decision, ..
                        } if request_id == &request => {
                            Some((row.seq.expect("the committed decision has a sequence"), *decision))
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(matches!(outcomes.as_slice(), [(_, Decision::Allow)]));
            if withdraw {
                assert!(published.is_empty());
            } else {
                assert_eq!(published, outcomes);
            }
            assert!(
                matches!(events.last().map(|row| &row.body), Some(CustomEventBody::Event(event)) if matches!(event.as_ref(), WbEvent::TurnEnd { status: TurnStatus::Interrupted, cost_usd: None, .. }))
            );
        } else {
            assert!(published.is_empty());
            assert!(saved_approval_outcomes(&reopened, process.id(), &request).is_empty());
            assert!(!events.iter().any(|row| matches!(&row.body, CustomEventBody::Event(event) if matches!(event.as_ref(), WbEvent::TurnEnd { .. }))));
        }
    }
}

#[runtime_test(flavor = "multi_thread", worker_threads = 2)]
pub async fn runtime_withholds_committed_readiness_and_text_after_withdrawal() {
    for startup in [true, false] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let (mut process, entered, release) = if startup {
            let (entered, release) = fixture.pause_publication(0);
            (fixture.fresh(&wb).await, entered, release)
        } else {
            let mut process = fixture.fresh(&wb).await;
            ready(&mut process).await;
            process
                .prompt("late-approval".into())
                .expect("start the permission turn");
            ask(&mut process).await;
            let (entered, release) = fixture.pause_publication(1);
            std::fs::write(fixture.dir.path().join("release-output"), "").expect("release the late text");
            event(
                &mut process,
                |event| matches!(event, LocalEvent::Delta { text, .. } if text == " late"),
            )
            .await;
            (process, entered, release)
        };

        timeout(Duration::from_secs(5), entered)
            .await
            .expect("reach publication after the store commit")
            .expect("signal publication");
        let history = wb.custom_acp_history();
        if startup {
            assert_eq!(
                history.threads().expect("read committed session")[0]
                    .native_id
                    .as_deref(),
                Some("sample")
            );
        } else {
            assert!(history.events(process.id()).expect("read committed text").iter().any(|row| {
                matches!(&row.body, CustomEventBody::Event(event) if matches!(event.as_ref(), WbEvent::Text { text, .. } if text == " late"))
            }));
        }
        wb.request_stop_local_acp();
        *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
        release.send(()).expect("let the actor check the current owner");
        timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("drain the old process")
            .expect("stop the session");
        assert!(
            process.events().try_recv().is_err(),
            "no committed event is published after withdrawal"
        );
    }
}

#[runtime_test(flavor = "multi_thread", worker_threads = 2)]
pub async fn runtime_withholds_late_deltas_after_withdrawal_but_preserves_text() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("late-approval".into())
        .expect("start the permission turn");
    let request = ask(&mut process).await;
    let (entered, release) = fixture.pause_publication(0);
    std::fs::write(fixture.dir.path().join("release-output"), "").expect("release the late delta");
    timeout(Duration::from_secs(5), entered)
        .await
        .expect("reach late delta publication")
        .expect("signal publication");
    // Withhold the account before requesting Stop to exercise an identity change that leads the drain.
    *fixture.host.0.lock().expect("withdraw the fixture owner") = None;
    release.send(()).expect("let the actor check the current owner");
    timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("bounded cleanup")
        .expect("owner withdrawal stops the turn");
    assert!(
        process.events().try_recv().is_err(),
        "late data stays out of the old stream"
    );
    *fixture.host.0.lock().expect("restore the fixture owner") = Some(fixture.owner);
    drop(wb);

    let reopened = fixture.workbench();
    assert_interrupted(&reopened, process.id(), &["First second", " late"], &[request], None);
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_drains_final_text_when_allow_or_deny_hits_broken_pipe() {
    for allow in [true, false] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process
            .prompt("broken-decision".into())
            .expect("queue the broken decision turn");
        let request = ask(&mut process).await;
        std::fs::write(fixture.dir.path().join("release-output"), "").expect("close the offline peer input");
        timeout(Duration::from_secs(5), async {
            while !fixture.trace().iter().any(|row| row["decision_input_closed"] == true) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("peer closes stdin before decision dispatch");
        process
            .decide(request.clone(), allow)
            .expect("reserve the decision while the peer is alive");
        timeout(Duration::from_secs(1), process.control.decisions.closed())
            .await
            .expect("broken pipe closes admission");
        std::fs::write(fixture.dir.path().join("release-exit"), "").expect("send final text and exit");
        let error = timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("bounded drain after the approval write fails")
            .expect_err("show the peer exit code");
        assert!(error.contains("exit status: 25"), "{error}");
        assert!(!fixture.trace().iter().any(|row| row["decision"].is_string()));
        drop(wb);

        let reopened = fixture.workbench();
        assert_interrupted(
            &reopened,
            process.id(),
            &["First second", " after failed decision"],
            std::slice::from_ref(&request),
            Some(&error),
        );
        assert_eq!(
            saved_approval_outcomes(&reopened, process.id(), &request),
            [Decision::Expired]
        );
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_keeps_the_remaining_events_when_an_approval_cancellation_hits_broken_pipe() {
    let cases: [(&str, &[&str]); 2] = [
        (
            "result-before-broken-cancel",
            &["First second", " completed", "expired", "turn end"],
        ),
        (
            "tool-before-broken-cancel",
            &[
                "First second",
                "expired",
                " before tool result",
                "tool result",
                " completed",
                "turn end",
            ],
        ),
    ];
    for (script, expected) in cases {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb).await;
        ready(&mut process).await;
        process
            .prompt(script.into())
            .expect("start a turn with a pending approval");
        let request = ask(&mut process).await;
        std::fs::write(fixture.dir.path().join("release-output"), "").expect("close stdin and emit turn output");

        timeout(Duration::from_secs(1), process.control.decisions.closed())
            .await
            .expect("enter the no-write drain before the peer exits");
        assert!(process.decide(request.clone(), true).is_err());
        std::fs::write(fixture.dir.path().join("release-exit"), "").expect("allow the peer to exit successfully");
        timeout(Duration::from_secs(5), process.wait())
            .await
            .expect("finish the bounded drain")
            .expect("completed turn followed by clean exit");
        drop(wb);

        let reopened = fixture.workbench();
        let events = reopened
            .custom_acp_history()
            .events(process.id())
            .expect("read reopened history");
        let mut timeline = Vec::new();
        for row in &events {
            let CustomEventBody::Event(event) = &row.body else {
                panic!("no gaps in completed history")
            };
            match event.as_ref() {
                WbEvent::Text { text, .. } => timeline.push(text.as_str()),
                WbEvent::ToolResult { .. } => timeline.push("tool result"),
                WbEvent::ApprovalResolved {
                    request_id, decision, ..
                } => {
                    assert_eq!(request_id, &request);
                    assert_eq!(*decision, Decision::Expired);
                    timeline.push("expired");
                }
                WbEvent::TurnEnd {
                    status,
                    cost_usd,
                    error,
                    ..
                } => {
                    assert_eq!(*status, TurnStatus::Completed);
                    assert_eq!(*cost_usd, None);
                    assert_eq!(*error, None);
                    timeline.push("turn end");
                }
                _ => {}
            }
        }
        assert_eq!(timeline, expected, "{script}");
    }
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_drains_the_original_claim_before_moving_a_verified_scope() {
    const RENAMED: &str = "offline|renamed";
    const ORG: &str = "stable-organization";
    let fixture = Fixture::new();
    let db = fixture.dir.path().join("approvals.db");
    let wb = fixture.workbench();
    wb.bind_local_acp_scope(&db, SCOPE, fixture.owner, ORG)
        .expect("bind the original scope");
    fixture.approve(true);
    let revision = fixture
        .registry()
        .resolve(fixture.id, fixture.owner)
        .expect("approved profile")
        .revision();
    let mut peer = fixture.fresh(&wb).await;
    ready(&mut peer).await;
    peer.prompt("parallel-approval".into())
        .expect("queue a turn with partial text");
    let requests = [ask(&mut peer).await, ask(&mut peer).await];
    let id = peer.id().to_owned();
    let stored_claim = || {
        rusqlite::Connection::open(fixture.store_path())
            .expect("open the history for a claim check")
            .query_row("select scope,run_token from custom_threads where id=?1", [&id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<Vec<u8>>>(1)?))
            })
            .expect("read the original claim")
    };
    let original = stored_claim();
    assert!(original.1.is_some());
    crate::scope_rename::rename(&fixture.store_path(), SCOPE, RENAMED).expect("run the built-in rename");
    assert_eq!(stored_claim(), original);
    assert!(
        wb.move_local_acp_scope(&db, SCOPE, RENAMED, fixture.owner, ORG)
            .is_err()
    );
    assert_eq!(stored_claim(), original);

    *fixture.host.0.lock().expect("withdraw the original owner") = None;
    wb.drain_local_acp().await;
    peer.wait().await.expect("drain the peer and commit its original claim");
    assert_eq!(stored_claim(), (SCOPE.into(), None));

    assert!(
        wb.move_local_acp_scope(&db, SCOPE, RENAMED, fixture.owner, "other-organization")
            .is_err()
    );
    assert!(
        !wb.move_local_acp_scope(
            &db,
            SCOPE,
            RENAMED,
            LocalScope {
                user: Uuid::new_v4(),
                ..fixture.owner
            },
            ORG
        )
        .expect("other account has no matching data")
    );
    assert!(
        !wb.move_local_acp_scope(
            &db,
            SCOPE,
            RENAMED,
            LocalScope {
                installation: Uuid::new_v4(),
                ..fixture.owner
            },
            ORG
        )
        .expect("other installation has no matching data")
    );
    assert!(
        wb.move_local_acp_scope(&db, SCOPE, "other-gateway|renamed", fixture.owner, ORG)
            .is_err()
    );
    assert_eq!(stored_claim(), (SCOPE.into(), None));
    assert!(
        wb.move_local_acp_scope(&db, SCOPE, RENAMED, fixture.owner, ORG)
            .expect("move the verified scope")
    );
    assert_eq!(stored_claim(), (RENAMED.into(), None));
    assert!(fixture.registry().resolve(fixture.id, fixture.owner).is_none());

    *fixture.host.3.lock().expect("set the new handle") = RENAMED;
    wb.set_scope(RENAMED);
    *fixture.host.0.lock().expect("activate the renamed owner") = Some(fixture.owner);
    assert_interrupted(&wb, &id, &["First second"], &requests, None);
    let mut renamed = Profiles::open(&db, RENAMED, fixture.owner, |_, _| fixture.values.clone())
        .expect("open the registry under the new handle");
    assert_eq!(
        renamed
            .resolve(fixture.id, fixture.owner)
            .expect("keep the original approval")
            .revision(),
        revision
    );
    let mut resumed = wb
        .start_local_acp_fixture(StartLocal::Resume { id: &id }, &mut renamed, fixture.dir.path())
        .await
        .expect("resume the original conversation under the new handle");
    ready(&mut resumed).await;
    resumed.stop().await.expect("finish the resumed process");
    assert!(fixture.trace().iter().any(|record| record["method"] == "session/load"));
}

// Register each case here so Workbench and the Desktop runner select the same tests.
#[doc(hidden)]
#[macro_export]
macro_rules! local_acp_runtime_tests {
    ($cases:ident) => {
        $crate::local_acp_runtime_tests!(@register $cases;
            runtime_streams_unpriced_turns_and_resumes_after_restart,
            runtime_cancels_pending_approval_then_runs_the_queued_turn,
            runtime_drains_a_stuck_turn_and_its_descendant,
            runtime_account_switch_during_startup_drains_before_the_next_claim,
            runtime_reopens_partial_text_after_stop_exit_or_oversized_input,
            runtime_prompt_admission_reports_saturation_without_losing_queued_turns,
            runtime_reports_startup_exit_without_child_stderr,
            runtime_reopens_expired_approvals_after_signout_or_shutdown,
            runtime_rejects_approval_when_stdout_closes_before_the_peer_exits,
            runtime_stops_when_late_output_meets_a_withdrawn_owner,
            runtime_keeps_genuine_store_failures_visible,
            runtime_keeps_final_unterminated_text_without_accepting_final_approvals,
            runtime_processes_prompts_and_decisions_while_peer_floods_output,
            runtime_revokes_an_admitted_allow_before_the_reply_is_complete,
            runtime_preserves_a_dispatched_allow_after_owner_withdrawal,
            runtime_drains_text_after_observed_exit_without_answering_buffered_permissions,
            runtime_drains_remaining_text_when_a_reply_gets_broken_pipe_before_exit,
            runtime_recovers_a_delivered_decision_only_when_shutdown_can_commit,
            runtime_withholds_committed_readiness_and_text_after_withdrawal,
            runtime_withholds_late_deltas_after_withdrawal_but_preserves_text,
            runtime_drains_final_text_when_allow_or_deny_hits_broken_pipe,
            runtime_keeps_the_remaining_events_when_an_approval_cancellation_hits_broken_pipe,
            runtime_drains_the_original_claim_before_moving_a_verified_scope,
            custom_peer_inherits_only_standard_descriptors in descriptors,
            runtime_ends_a_marked_descendant_in_a_separate_session in leftovers,
            runtime_force_stop_ends_detached_descendants_before_the_actor_can_clean_up in leftovers,
            runtime_reaps_detached_descendants_that_hold_stdout_open_on_peer_exit in leftovers,
            action_discovery_lists_only_the_current_session_read in memory::current_session,
            each_authenticated_peer_reads_its_own_session in memory::current_session,
            the_old_bearer_cannot_read_after_its_history_claim_is_replaced in memory::current_session,
            unrelated_queries_do_not_list_a_local_action in memory::current_session,
            null_query_lists_the_available_local_action in memory::current_session,
            non_text_query_returns_the_shared_input_error in memory::current_session,
            the_memory_grant_refuses_another_app_action in memory::current_session,
            current_session_refuses_a_caller_supplied_target in memory::current_session,
            approved_memory_can_save_a_note in memory,
            enabled_tools_require_the_memory_group in memory,
            a_second_tool_group_refuses_the_entire_launch in memory,
            withdrawn_memory_approval_refuses_a_selected_launch in memory,
            dispatch_refuses_a_token_after_the_reviewed_approval_is_replaced in memory,
            parallel_memory_requests_succeed_during_a_registry_write_transaction in memory,
            a_memory_token_cannot_start_a_subsession in memory,
            a_stopped_peer_loses_its_memory_token in memory,
            enabling_memory_after_launch_does_not_grant_store_access in memory,
            with_local_memory_off_the_tools_reach_only_the_project in memory,
            a_project_cannot_supply_the_memory_policy_for_another_checkout in memory,
            a_review_worktree_saves_memory_to_its_repository in memory,
            restart_recovers_the_original_claim_only_after_the_previous_owner_exits in recovery,
            restart_completes_a_pending_move_before_renaming_to_the_current_handle in recovery,
            rename_releases_the_reaped_claim_after_failed_exit_storage in recovery,
            queued_allow_yields_to_the_buffered_tool_withdrawal in timing,
            cancellation_replies_share_one_write_budget in timing,
            force_stop_kills_the_running_peer_and_its_descendant in timing,
            force_stop_kills_a_peer_that_registers_after_the_deadline in timing,
        );
    };
    (@register $cases:ident; $($test:ident $(in $first:ident $(:: $rest:ident)*)?),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                $cases::$($first:: $($rest::)*)?$test();
            }
        )*
    };
}

#[cfg(test)]
mod registered {
    use super as cases;

    local_acp_runtime_tests!(cases);
}
