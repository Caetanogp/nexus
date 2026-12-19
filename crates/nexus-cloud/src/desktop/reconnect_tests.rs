//! A reconnect to a machine that runs is not a start: the session never reads "Starting a machine" while its machine
//! runs, a call does not wake a running machine, and a Gateway list from before a wake does not put it back to sleep.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use nexus_client::{Client, ClientOptions};
use nexus_desktop_core::settings::Settings;
use nexus_remote::client::Pushed;
use nexus_remote::install::{Fetch, Installer, Source};
use nexus_remote::machine::{Opened, Sink};
use nexus_remote::ssh::Target;
use serde_json::{Value, json};

use super::*;
use crate::fake::{Config, FakeBoat};
use crate::fake_gateway::{FakeGateway, GatewayConfig};
use crate::link::Provision;

const TOKEN: &str = "nxd_test";

pub(super) struct TestEnv {
    settings: Mutex<Settings>,
    vault: Vault,
    client: Client,
    pub(super) data: PathBuf,
    /// Every `cloud:progress` sent.
    progress: Mutex<Vec<CloudProgress>>,
}

impl TestEnv {
    pub(super) fn progress(&self) -> Vec<CloudProgress> {
        self.progress.lock().expect("progress").clone()
    }
}

pub(super) struct NoSink;

impl Sink for NoSink {
    fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

    fn push(&self, _push: &Pushed) {}
    fn status(&self, _status: &Status) {}
}

impl CloudEnv for TestEnv {
    fn settings(&self) -> Settings {
        self.settings.lock().expect("settings").clone()
    }

    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        change(&mut self.settings.lock().expect("settings"));
        Ok(())
    }

    fn vault(&self) -> Vault {
        self.vault.clone()
    }

    fn gateway(&self) -> Option<Client> {
        Some(self.client.clone())
    }

    fn emit(&self, event: &str, payload: Value) {
        if event == "cloud:progress" {
            let progress = CloudProgress {
                machine: payload["machine"].as_str().unwrap_or_default().into(),
                // Only the end matters here: every other step titles the session as a start.
                step: match payload["step"].as_str() {
                    Some("ready") => CloudStep::Ready,
                    _ => CloudStep::Start,
                },
                detail: payload["detail"].as_str().map(String::from),
                error: payload["error"].as_str().map(String::from),
                code: None,
                wake: payload["wake"].as_bool().unwrap_or(false),
            };
            self.progress.lock().expect("progress").push(progress);
        }
    }

    fn sink(&self, _machine: &str) -> Arc<dyn Sink> {
        Arc::new(NoSink)
    }

    fn source(&self) -> Source {
        Source::Local {
            path: self.data.join("unused"),
        }
    }

    fn fetch(&self) -> Option<Fetch> {
        None
    }

    fn data_dir(&self) -> PathBuf {
        self.data.clone()
    }

    fn provision<'a>(
        &'a self,
        _target: &'a Target,
        _setup: &'a Provision,
    ) -> BoxFuture<'a, Result<HashMap<String, String>, crate::Error>> {
        Box::pin(async { Ok(HashMap::from([("provisioned".into(), "yes".into())])) })
    }

    fn open_host(&self, _installer: Installer) -> BoxFuture<'static, Result<Opened, String>> {
        Box::pin(async { Err("no host in these tests".into()) })
    }
}

pub(super) struct Rig {
    _boat: FakeBoat,
    pub(super) gateway: FakeGateway,
    pub(super) env: Arc<TestEnv>,
    pub(super) cloud: Cloud,
    pub(super) id: String,
}

/// A running machine this device knows (listed, saved Ready), with no create or wake asked for here.
pub(super) async fn running() -> Rig {
    let boat = FakeBoat::start(Config::default()).await.expect("the fake boat");
    let gateway = FakeGateway::start(GatewayConfig {
        tokens: vec![TOKEN.into()],
        boat_url: boat.url(),
        boat_key: "boat_fake".into(),
        capacity: None,
    })
    .await
    .expect("the fake Gateway");
    let mut options = ClientOptions::new(&gateway.url());
    options.api_key = Some(TOKEN.into());
    let client = Client::new(options);
    let data = std::env::temp_dir().join(format!("nexus-reconnect-{}", uuid::Uuid::new_v4().simple()));
    let env = Arc::new(TestEnv {
        settings: Mutex::new(Settings::default()),
        vault: Vault::Memory(Default::default()),
        client: client.clone(),
        data,
        progress: Mutex::default(),
    });
    let cloud = Cloud::new(env.clone(), Options::default());
    cloud.set_host_online_wait(Duration::from_millis(200));
    let body = json!({ "repo": "acme/web", "agent": "claude", "prompt": "Fix the login" });
    let session = client.post("/v1/sessions", body).await.expect("a session");
    let id = session["machine"]["id"].as_str().expect("its machine").to_string();
    let owner = cloud.inner.owner().expect("signed in");
    let provider = cloud.inner.provider(owner).expect("Gateway");
    wait_ready(&*provider, &id, WAKE_DEADLINE, |_| {}).await.expect("ready");
    cloud.sync().await.expect("the machine list");
    assert_eq!(cloud.inner.cloud_setting(&id).expect("saved").state, CloudState::Ready);
    Rig {
        _boat: boat,
        gateway,
        env,
        cloud,
        id,
    }
}

#[tokio::test]
async fn a_cloud_sink_forwards_draft_retirement_only_for_its_current_owner() {
    use nexus_workbench::draft_boundary::DraftTarget;

    #[derive(Default)]
    struct Drafts(Mutex<Vec<String>>);

    impl Sink for Drafts {
        fn push(&self, _: &Pushed) {}
        fn status(&self, _: &Status) {}
        fn retire_draft(&self, thread: &str, target: DraftTarget<'_>) {
            assert!(target.matches("answer", None));
            assert!(!target.matches("successor", None));
            self.0.lock().expect("retirements").push(thread.into());
        }
    }

    let rig = running().await;
    let owner = rig.cloud.inner.owner().expect("fixture owner");
    let app = Arc::new(Drafts::default());
    let sink = CloudSink {
        inner: Arc::downgrade(&rig.cloud.inner),
        id: rig.id,
        owner,
        app: app.clone(),
    };
    let answer = DraftTarget::Item {
        id: "answer",
        parent: None,
    };
    sink.retire_draft("owned", answer);
    rig.cloud.inner.revoke(owner, Unavailable::SignedOut);
    let replacement = rig.cloud.inner.owner().expect("new owner generation");
    assert_ne!(owner, replacement);
    sink.retire_draft("stale", answer);
    let current = CloudSink {
        owner: replacement,
        ..sink
    };
    current.retire_draft("replacement", answer);
    assert_eq!(*app.0.lock().expect("retirements"), ["owned", "replacement"]);
}

/// The steps said for `id` that are not failures and not the end: what titles the session "Starting a machine".
fn start_steps(progress: &[CloudProgress], id: &str) -> Vec<CloudProgress> {
    progress
        .iter()
        .filter(|p| p.machine == id && p.error.is_none() && p.step != CloudStep::Ready)
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconnect_to_a_running_machine_says_no_start_steps() {
    let rig = running().await;
    let owner = rig.cloud.inner.owner().expect("signed in");
    // Every connect here gets as far as installing the host, then fails: a full reconnect over SSH.
    let Err(refused) = rig.cloud.inner.reach(owner, &rig.id).await else {
        panic!("no host to open");
    };
    assert!(
        refused.message.contains("no host in these tests"),
        "{}",
        refused.message
    );
    assert_eq!(start_steps(&rig.env.progress(), &rig.id), Vec::new());

    // A wake is a start: its steps show, marked as a wake. The gate holds a connect the relay began before the wake
    // (its retry of the failed one): that connect reads the wake when it goes on, not before.
    let live = rig.cloud.inner.live_get(&rig.id).expect("live");
    let gate = live.gate.lock().await;
    rig.cloud.wake(&rig.id).expect("a wake");
    drop(gate);
    let _ = rig.cloud.inner.reach(owner, &rig.id).await;
    let steps = start_steps(&rig.env.progress(), &rig.id);
    assert!(!steps.is_empty(), "a wake said no steps");
    assert!(steps.iter().all(|step| step.wake), "{steps:?}");
    let _ = std::fs::remove_dir_all(&rig.env.data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_asked_before_a_wake_does_not_put_the_machine_back_to_sleep() {
    let rig = running().await;
    let inner = &rig.cloud.inner;
    let owner = inner.owner().expect("signed in");
    let asked = Instant::now();
    inner.wake(owner, &rig.id).expect("a wake");
    // The wake's connect finished: the flag is down, as after any connect.
    let live = inner.live_get(&rig.id).expect("live");
    live.wake.store(false, Ordering::SeqCst);
    let sleeping = Machine {
        id: rig.id.clone(),
        name: String::new(),
        state: ProviderState::Sleeping,
        provider_state: "sleeping".into(),
        size: None,
        labels: Default::default(),
        stopped_at: None,
        data_expired_at: None,
    };
    inner.apply(owner, &rig.id, &sleeping, asked);
    assert!(
        !live.asleep.load(Ordering::SeqCst),
        "the old list parked the woken relay"
    );
    assert!(!live.remote().expect("its relay").is_held());
    assert_ne!(inner.cloud_setting(&rig.id).expect("saved").state, CloudState::Sleeping);

    // A list asked after the wake says the truth: Gateway put it to sleep since.
    inner.apply(owner, &rig.id, &sleeping, Instant::now());
    assert!(live.asleep.load(Ordering::SeqCst));
    let _ = std::fs::remove_dir_all(&rig.env.data);
}

#[test]
fn a_call_wakes_only_a_machine_that_does_not_run() {
    let lost = Status::Unreachable {
        error: "connection reset".into(),
        retry_in_secs: 4,
    };
    // The reported bug: a running machine whose link dropped was woken, and read "Starting a machine".
    assert_eq!(connect_by(false, CloudState::Ready, &lost), ConnectBy::Reconnect);
    assert_eq!(connect_by(false, CloudState::Starting, &lost), ConnectBy::Wake);
    assert_eq!(connect_by(true, CloudState::Ready, &Status::Closed), ConnectBy::Wake);
    assert_eq!(
        connect_by(false, CloudState::Ready, &Status::Connecting { attempt: 1 }),
        ConnectBy::Wait
    );
}

#[tokio::test]
async fn cloud_catch_up_reaches_only_the_current_relay_and_owner() {
    #[derive(Default)]
    struct CatchUps(Mutex<Vec<Remote>>);

    impl Sink for CatchUps {
        fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

        fn push(&self, _push: &Pushed) {}
        fn status(&self, _status: &Status) {}
        fn caught_up(&self, remote: &Remote) {
            self.0
                .lock()
                .expect("lock the captured cloud catch-ups")
                .push(remote.clone());
        }
    }

    let rig = running().await;
    let inner = &rig.cloud.inner;
    let owner = inner.owner().expect("get the initial cloud owner");
    let live = inner.live_of(&rig.id);
    let capture = Arc::new(CatchUps::default());
    let sink = CloudSink {
        inner: Arc::downgrade(inner),
        id: rig.id.clone(),
        owner,
        app: capture.clone(),
    };
    let replace = || {
        inner
            .while_owner(owner, || inner.start_remote(owner, &rig.id, &live))
            .expect("start a relay for the initial cloud owner");
        live.remote().expect("get the relay for the initial cloud owner")
    };
    let original = replace();
    sink.caught_up(&original);
    let replacement = replace();
    sink.caught_up(&original);
    sink.caught_up(&replacement);
    inner.revoke(owner, Unavailable::NotAllowed);
    // Even if the machine is listed again, callbacks owned by the revoked sign-in cannot run.
    let current_owner = inner.owner().expect("bind the cloud owner after revocation");
    let new_live = inner.live_of(&rig.id);
    inner
        .while_owner(current_owner, || inner.start_remote(current_owner, &rig.id, &new_live))
        .expect("start a relay for the current cloud owner");
    let current = new_live.remote().expect("get the relay for the current cloud owner");
    sink.caught_up(&current);
    CloudSink {
        owner: current_owner,
        ..sink
    }
    .caught_up(&current);
    let forwarded = capture.0.lock().expect("read the captured cloud catch-ups");
    assert_eq!(forwarded.len(), 3);
    assert!(forwarded[0].same_relay(&original));
    assert!(forwarded[1].same_relay(&replacement));
    assert!(forwarded[2].same_relay(&current));
    current.close();
}
