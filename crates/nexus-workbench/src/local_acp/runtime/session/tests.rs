mod timing;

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

    fn protect_local_acp(&self, spec: &process::Spawn) -> Result<process::Spawn> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp");
        assert!(spec.program.starts_with(dir), "execute only the offline fixture");
        Ok(spec.clone())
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
        let dir = tempfile::tempdir().expect("peer working folder");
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
        Workbench::new(
            Store::open(&self.store_path()).expect("open fixture history"),
            self.host.clone(),
            Config {
                scope: SCOPE.into(),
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
        let command = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/acp")
            .join(if load { "load" } else { "fresh" });
        let profile = Profile::parse(
            &json!({
                "version": 1, "protocol": "acp", "name": "Offline peer",
                "command": command, "env": self.values.keys().collect::<Vec<_>>(),
                "args": if load { vec!["--stdio"] } else { Vec::new() },
            })
            .to_string(),
        )
        .expect("parse fake peer profile");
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

    fn fresh(&self, wb: &Workbench) -> LocalProcess {
        let mut profiles = self.registry();
        let selection = wb
            .custom_acp_history()
            .select(SessionIdentity::Acp(self.id), &mut profiles)
            .expect("select fixture approval");
        wb.start_local_acp(
            StartLocal::Fresh {
                selection,
                project_id: "fixture",
                title: "Offline",
            },
            &mut profiles,
            self.dir.path(),
        )
        .expect("launch fixture peer")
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

#[tokio::test]
async fn runtime_streams_unpriced_turns_and_resumes_after_restart() {
    let fixture = Fixture::new();
    fixture.approve(true);
    let id = {
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb);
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
        .start_local_acp(
            StartLocal::Resume { id: &id },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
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
        assert!(
            record
                .iter()
                .filter(|(name, _)| *name != "ACP_SAMPLE")
                .all(|(_, value)| value == false)
        );
    }
    assert!(trace.iter().filter(|record| record["env"].is_object()).count() >= 2);
    fixture
        .registry()
        .revoke(fixture.id, fixture.owner)
        .expect("revoke the saved approval");
    assert!(
        wb.start_local_acp(
            StartLocal::Resume { id: &id },
            &mut fixture.registry(),
            fixture.dir.path()
        )
        .is_err()
    );
    assert_eq!(
        history.events(&id).expect("read history after revocation").len(),
        events.len()
    );
}

#[tokio::test]
async fn runtime_cancels_pending_approval_then_runs_the_queued_turn() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb);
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
        .start_local_acp(
            StartLocal::Resume { id: process.id() },
            &mut fixture.registry(),
            fixture.dir.path(),
        )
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

#[tokio::test]
async fn runtime_drains_a_stuck_turn_and_its_descendant() {
    let fixture = Fixture::new();
    fixture.approve(true);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb);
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
        while Path::new(&format!("/proc/{pid}")).exists() {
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

#[tokio::test]
async fn runtime_drains_final_text_when_allow_or_deny_hits_broken_pipe() {
    for allow in [true, false] {
        let fixture = Fixture::new();
        fixture.approve(false);
        let wb = fixture.workbench();
        let mut process = fixture.fresh(&wb);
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
