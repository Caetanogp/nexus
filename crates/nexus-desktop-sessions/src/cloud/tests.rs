//! Cloud machines in this build, against nexus-cloud's fake Gateway (`/v1/cloud/machines` and `/v1/sessions`, on a
//! fake provider) and a Nexus host in memory (`machines/tests.rs`'s): no SSH, no network, no real machine and no real
//! Gateway.
//! `nexus_cloud::desktop` starts each session, then wakes, sets up and connects its machine; this covers what this
//! build adds around it: a new cloud session from start to its first message, the sidebar's machine and its words, a
//! sleeping machine waking for a call the person makes (and not for a background one), Gateway's list from another
//! device, Gateway's refusals, a failed step and its Try again, and the end of a session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_client::{Client, ClientOptions};
use nexus_cloud::fake::{Config, FakeBoat};
use nexus_cloud::fake_gateway::{FakeGateway, GatewayConfig};
use nexus_cloud::link::Provision;
use nexus_desktop_core::secrets::Vault;
use nexus_desktop_core::settings::Settings;
use nexus_remote::install::{Fetch, Installer, Source};
use nexus_remote::machine::{Backoff, Opened, Sink, Status};
use nexus_remote::ssh::Target;
use nexus_workbench::api::PROTOCOL;
use nexus_workbench::event::{SessionAgent, Via};
use serde_json::Value;

use super::waiting::{Message, Push, Waiting};
use super::words::{self, End, StartLine};
use super::*;
use crate::code::Block;
use crate::machine_view::Action;
use crate::machines::tests::{Fake, machines, serve, until};
use crate::machines::{CloudView, HistoryRead};

const LAPTOP: &str = "nxd_laptop";
const DESKTOP: &str = "nxd_desktop";

/// A scratch folder for one test's keys, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("nexus-gpui-cloud-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        Scratch(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// This build around the cloud machines: settings in memory, an in-memory keychain, the Nexus sign-in, its machines
/// (`machines.rs`) for the relays and events, and the machine's host in memory instead of SSH.
struct TestEnv {
    settings: Mutex<Settings>,
    vault: Vault,
    gateway: Mutex<Option<Client>>,
    machines: Arc<Machines>,
    host: Arc<Fake>,
    data: PathBuf,
    /// Each event's name, in order.
    events: Mutex<Vec<String>>,
}

impl CloudEnv for TestEnv {
    fn settings(&self) -> Settings {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        let mut settings = self.settings.lock().map_err(|e| e.to_string())?;
        change(&mut settings);
        Ok(())
    }

    fn vault(&self) -> Vault {
        self.vault.clone()
    }

    fn gateway(&self) -> Option<Client> {
        self.gateway.lock().ok().and_then(|g| g.clone())
    }

    fn emit(&self, event: &str, payload: Value) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event.to_string());
        }
        self.machines.cloud_event(event, &payload, &self.settings());
    }

    fn sink(&self, machine: &str) -> Arc<dyn Sink> {
        self.machines.sink(machine)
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

    /// The machine in memory needs no setup.
    fn provision<'a>(
        &'a self,
        _target: &'a Target,
        _setup: &'a Provision,
    ) -> BoxFuture<'a, Result<HashMap<String, String>, nexus_cloud::Error>> {
        Box::pin(async { Ok(HashMap::new()) })
    }

    /// The machine's host, in memory: down while `host.up` is false, as an install that failed.
    fn open_host(&self, _installer: Installer) -> BoxFuture<'static, Result<Opened, String>> {
        let host = self.host.clone();
        Box::pin(async move {
            if !host.up.load(Ordering::SeqCst) {
                return Err("Could not install nexus-host: the download failed.".into());
            }
            host.opened.fetch_add(1, Ordering::SeqCst);
            let (client, server) = tokio::io::duplex(1 << 16);
            tokio::spawn(serve(host.clone(), server));
            Ok(Opened {
                stream: Box::new(client),
                token: "secret".into(),
                version: None,
                keep: None,
                protects_running_version: false,
                sign_in: None,
            })
        })
    }
}

impl TestEnv {
    fn sign_in(&self, gateway: &FakeGateway, token: Option<&str>) {
        let client = token.map(|token| {
            let mut options = ClientOptions::new(&gateway.url());
            options.api_key = Some(token.into());
            Client::new(options)
        });
        if let Ok(mut slot) = self.gateway.lock() {
            *slot = client;
        }
    }

    fn saw(&self, event: &str) -> bool {
        self.events
            .lock()
            .is_ok_and(|events| events.iter().any(|seen| seen == event))
    }
}

/// The fake cloud provider and the fake Gateway over it, which takes both devices' tokens.
async fn rig() -> (FakeBoat, FakeGateway) {
    let boat = FakeBoat::start(Config::default()).await.expect("the fake boat");
    let gateway = FakeGateway::start(GatewayConfig {
        tokens: vec![LAPTOP.into(), DESKTOP.into()],
        boat_url: boat.url(),
        boat_key: "boat_fake".into(),
        capacity: None,
    })
    .await
    .expect("the fake Gateway");
    (boat, gateway)
}

/// Device `token`'s app: its machines, its environment and its cloud machines, signed in to `gateway`.
fn device(dir: &Path, gateway: &FakeGateway, token: &str) -> (Arc<Machines>, Arc<TestEnv>, Cloud, Arc<Fake>) {
    let host = Fake::new(PROTOCOL);
    let machines = machines(&host);
    let env = Arc::new(TestEnv {
        settings: Mutex::new(Settings::default()),
        vault: Vault::Memory(Default::default()),
        gateway: Mutex::new(None),
        machines: machines.clone(),
        host: host.clone(),
        data: dir.join(format!("data-{token}")),
        events: Mutex::new(Vec::new()),
    });
    env.sign_in(gateway, Some(token));
    let options = Options {
        local_gh: dir.join("no-local-gh"),
        backoff: Backoff {
            first: Duration::from_millis(50),
            max: Duration::from_millis(200),
            healthy: Duration::from_secs(60),
        },
        // The tests ask for the list themselves.
        poll: Duration::from_secs(3600),
        sync_fresh: Duration::ZERO,
        github_api: "http://127.0.0.1:1".into(),
        wake_wait: Duration::from_secs(60),
    };
    let cloud = Cloud::new(env.clone(), options);
    machines.set_cloud(cloud.clone());
    cloud.start();
    (machines, env, cloud, host)
}

const SESSION_1: &str = "t_00000000-0000-4000-8000-000000000001";
const SESSION_2: &str = "t_00000000-0000-4000-8000-000000000002";
const SESSION_3: &str = "t_00000000-0000-4000-8000-000000000003";
const SESSION_4: &str = "t_00000000-0000-4000-8000-000000000004";
const SESSION_5: &str = "t_00000000-0000-4000-8000-000000000005";
const SESSION_6: &str = "t_00000000-0000-4000-8000-000000000006";
const SESSION_7: &str = "t_00000000-0000-4000-8000-000000000007";
const SESSION_8: &str = "t_00000000-0000-4000-8000-000000000008";

fn start(session_id: &str) -> CloudStart {
    let repo = "https://github.com/acme/api";
    CloudStart {
        request_id: session_id.strip_prefix("t_").expect("session ID prefix").into(),
        repo: repo.into(),
        new: NewSession {
            project_id: String::new(),
            agent: SessionAgent::Claude,
            model: None,
            permission_mode: "default".into(),
            effort: None,
            via: Via::Nexus,
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: "Fix the login\nand its tests".into(),
            attachments: Default::default(),
        },
        waiting: Waiting::default(),
        run: crate::cloud::run_of(repo),
        memory: None,
        account: None,
    }
}

fn only(machines: &Machines) -> CloudView {
    machines.cloud().into_iter().next().expect("a cloud machine")
}

/// A file the person attached.
fn file(name: &str) -> crate::attachments::Attachment {
    crate::attachments::Attachment {
        id: 1,
        name: name.into(),
        bytes: Arc::new(vec![b'a'; 4]),
        media_type: None,
        thumbnail: None,
        artifact: None,
    }
}

fn now() -> i64 {
    1_793_534_400_000
}

/// A cloud machine in `state`, with a session, as the words tests read it.
fn machine_info(state: CloudState) -> CloudInfo {
    CloudInfo {
        provider: "boat".into(),
        size: "default".into(),
        vcpu: None,
        memory_gb: None,
        state,
        error: None,
        sleeping_since: None,
        session_id: Some("t_1".into()),
        title: Some("Fix the login".into()),
        queued_until: None,
        stop_reason: None,
        repo: None,
        thread_id: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cloud_session_starts_through_gateway_on_a_machine_of_its_own_and_runs_there() {
    let dir = Scratch::new("start");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = {
        let env = env.clone();
        move || env.settings()
    };
    let plan = start(SESSION_1);
    let made = project_start::start(&machines, &cloud, &settings, &plan).await;
    let thread = made.expect("started");
    assert!(thread.starts_with("t_"), "Gateway named the session's thread: {thread}");

    // One machine, for Gateway's session, connected and read: the sidebar lists the session under it.
    let machine = only(&machines);
    let session = plan.run.session().expect("Gateway's session");
    assert!(session.starts_with("cs_"), "{session}");
    assert_eq!(machine.info.session_id.as_deref(), Some(session.as_str()));
    assert_eq!(machine.info.title.as_deref(), Some("Fix the login"));
    // The machine is "Cloud", never its session's title (#1495), and it is saved that way too.
    assert_eq!(machine.label(crate::machines::Room::Compact), "Cloud");
    assert!(
        env.settings()
            .machines
            .iter()
            .all(|saved| saved.name != "Fix the login")
    );
    assert!(matches!(machine.status, Status::Connected { .. }) && machine.read);
    assert_eq!(words::cloud_view(&machine.info, &machine.status, now()).label, "Ready");
    assert!(
        machines
            .projects()
            .iter()
            .any(|project| project.machine.as_deref() == Some(machine.id.as_str()))
    );
    // Through Gateway: the session and its machine, this device's key, then the host was reached. The app makes no
    // machine of its own.
    let calls: Vec<String> = gateway
        .calls()
        .iter()
        .map(|call| format!("{} {}", call.method, call.path))
        .collect();
    assert!(calls.contains(&"POST /sessions".to_string()), "{calls:?}");
    assert!(
        calls.iter().any(|call| call.ends_with(&format!("/sessions/{session}"))),
        "{calls:?}"
    );
    assert!(calls.iter().any(|call| call.ends_with("/access")), "{calls:?}");
    assert!(
        !gateway
            .calls()
            .iter()
            .any(|call| call.method == "POST" && call.path.is_empty()),
        "no machine is made outside Gateway's sessions"
    );
    assert!(env.saw("cloud:progress") && env.saw("cloud:state"));
    assert_eq!(host.opened.load(Ordering::SeqCst), 1);

    // A reply goes to the machine; the same start again (a retry) finds the session and makes no other machine.
    let sent = machines
        .call(
            &machine.id,
            "wb_send",
            serde_json::json!({ "threadId": &thread, "text": "And the docs" }),
        )
        .await;
    assert!(matches!(sent, Ok(Ok(_))), "{sent:?}");
    let again = project_start::start(&machines, &cloud, &settings, &start(SESSION_1)).await;
    assert_eq!(
        again.as_deref(),
        Ok(thread.as_str()),
        "the same session, the same machine"
    );
    assert_eq!(machines.cloud().len(), 1);
}

/// A start with neither a repository nor a project: an empty workspace, made through Gateway's sessions.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_empty_workspace_start_reaches_its_session() {
    let dir = Scratch::new("plain");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    let mut plan = start(SESSION_2);
    plan.repo = String::new();
    plan.run = crate::cloud::run_of("");
    let thread = project_start::start(&machines, &cloud, &settings, &plan)
        .await
        .expect("started");
    assert!(thread.starts_with("t_"), "Gateway named the session's thread: {thread}");
    let session = plan.machine_session().expect("Gateway's session");
    assert_eq!(only(&machines).info.session_id.as_deref(), Some(session.as_str()));
    let asked = gateway
        .calls()
        .into_iter()
        .find(|call| call.method == "POST" && call.path == "/sessions")
        .expect("a session start");
    assert!(asked.body.get("repo").is_none(), "no repository picked: {}", asked.body);
    assert!(asked.body.get("projectId").is_none(), "no project: {}", asked.body);
}

/// End while the start waits for its machine: its line names the start by Gateway's session, before a thread exists.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_end_before_a_thread_names_its_start_by_the_gateway_session() {
    let dir = Scratch::new("end-no-thread");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    // The host does not start: Gateway answered with a session and a machine, and no thread came.
    host.up.store(false, Ordering::SeqCst);
    let plan = start(SESSION_5);
    assert!(project_start::start(&machines, &cloud, &settings, &plan).await.is_err());
    let session = plan.machine_session().expect("Gateway's session");
    assert_eq!(plan.thread(), None, "the host named no thread");
    let named = plan.end_id("draft-1");
    assert_eq!(named, session, "End names Gateway's session");
    assert!(
        plan.is_session(&named),
        "the start is found by it, so End ends its start"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sleeping_machine_wakes_for_a_call_the_person_makes() {
    let dir = Scratch::new("wake");
    let (boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    let thread = project_start::start(&machines, &cloud, &settings, &start(SESSION_2))
        .await
        .expect("started");
    let id = only(&machines).id;

    // Asleep: the relay is held, and the sidebar shows only a quiet "Asleep": no Wake, no cost talk.
    cloud.sleep(&id).await.expect("asleep");
    let boat_id = gateway.boat_id(&id).expect("its boat machine");
    for _ in 0..100 {
        cloud.refresh().await;
        if only(&machines).info.state == CloudState::Sleeping {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let asleep = only(&machines);
    assert_eq!(asleep.info.state, CloudState::Sleeping);
    assert_eq!(asleep.status, Status::Closed);
    let view = words::cloud_view(&asleep.info, &asleep.status, now());
    assert_eq!((view.label, view.detail, view.action), ("Asleep", None, None));
    // Nothing is on its way until the person acts: no "Waking the machine" line above the composer.
    assert_eq!(words::coming(&asleep, now()), None);
    // Its session still belongs to it: a message sent there goes to it, and wakes it.

    // A background read does not wake it, and neither does opening its session to read it.
    for (call, args) in [
        ("wb_overview", serde_json::json!({})),
        (
            "wb_thread_page",
            serde_json::json!({ "threadId": &thread, "beforeSeq": null, "limit": 50 }),
        ),
        (
            "wb_thread_stream",
            serde_json::json!({ "threadId": &thread, "afterSeq": 0 }),
        ),
        ("wb_git_state", serde_json::json!({ "threadId": &thread })),
        // The trust notice in its transcript reads this by itself.
        ("wb_project_claude_trust", serde_json::json!({ "projectId": "p" })),
        // A terminal tab opens its shell as it shows.
        ("wb_shell_open", serde_json::json!({ "threadId": &thread })),
    ] {
        let read = machines.call(&id, call, args).await;
        assert_eq!(
            read.ok().and_then(Result::err).as_deref(),
            Some(nexus_cloud::desktop::ASLEEP),
            "{call}"
        );
    }
    // New terminal in the Commands tab, the Cloud panel's ports and the Browser tab's forward.
    let shell = machines
        .terminal(&id, &thread, "stage_shell", serde_json::json!({}))
        .await;
    assert!(matches!(shell, Ok(Err(_))), "{shell:?}");
    let asleep_now = Some(nexus_cloud::desktop::ASLEEP.to_string());
    assert_eq!(cloud.ports(&id).await.err(), asleep_now);
    assert_eq!(cloud.preview(&id, 3000).await.err(), asleep_now);
    assert_eq!(
        boat.state(&boat_id).as_deref(),
        Some("archived"),
        "still asleep at boat"
    );
    assert_eq!(host.opened.load(Ordering::SeqCst), 1, "no connect for a read");

    // A message the person sends wakes it, connects again and goes through.
    let sent = machines
        .call(
            &id,
            "wb_send",
            serde_json::json!({ "threadId": &thread, "text": "Go on" }),
        )
        .await;
    assert!(matches!(sent, Ok(Ok(_))), "{sent:?}");
    assert_eq!(host.opened.load(Ordering::SeqCst), 2, "a second connect after the wake");
    let awake = only(&machines);
    assert_eq!(awake.info.state, CloudState::Ready);
    assert!(matches!(awake.status, Status::Connected { .. }));
}

/// After a restart the machine sleeps and its threads are not read: the session on it (`t_…`) still finds its cloud
/// machine, so its Code view shows the session by its machine and a message wakes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sleeping_machines_session_is_found_by_its_thread_id_from_a_fresh_list() {
    let dir = Scratch::new("thread-id");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = {
        let env = env.clone();
        move || env.settings()
    };
    let plan = start(SESSION_2);
    let thread = project_start::start(&machines, &cloud, &settings, &plan)
        .await
        .expect("started");
    let session = plan.run.session().expect("Gateway's session");
    let id = only(&machines).id;

    // Asleep: its relay is held, and nothing reads its threads.
    cloud.sleep(&id).await.expect("asleep");
    for _ in 0..100 {
        cloud.refresh().await;
        if only(&machines).info.state == CloudState::Sleeping {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The app starts again: a fresh list reads what settings.json kept and Gateway's machines.
    let restarted = crate::machines::tests::machines(&Fake::new(PROTOCOL));
    restarted.sync(&env.settings());
    let listed = only(&restarted);
    assert_eq!(
        listed.info.state,
        CloudState::Sleeping,
        "asleep, as settings.json kept it"
    );
    assert!(!listed.read, "its threads were not read");
    assert_eq!(restarted.machine_of(&session).as_deref(), Some(id.as_str()));
    assert_eq!(
        restarted.machine_of(&thread).as_deref(),
        Some(id.as_str()),
        "the session on the machine finds it too, before its threads are read"
    );
}

/// Gateway refuses a wake on a plan's limit (429 `cloud_trial_limit`) in the background: the session's start line says
/// why in the same words as a refused start, with Try again, and the relay stops asking.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wake_gateway_refuses_says_why_on_the_start_line() {
    let dir = Scratch::new("wake-refused");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_8))
        .await
        .expect("started");
    let id = only(&machines).id;
    cloud.sleep(&id).await.expect("asleep");
    for _ in 0..100 {
        cloud.refresh().await;
        if only(&machines).info.state == CloudState::Sleeping {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    gateway.refuse_wakes(Some((429, "cloud_trial_limit")));
    cloud.wake(&id).expect("the wake is asked");
    let mut line = None;
    for _ in 0..200 {
        line = words::machine_line(&only(&machines), now());
        if matches!(line, Some(StartLine::Failed(_))) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let trial = words::refusal(429, "cloud_trial_limit").expect("words");
    assert_eq!(
        line,
        Some(StartLine::Failed(trial.into())),
        "not a moon that never changes"
    );
    let wakes = || {
        gateway
            .calls()
            .iter()
            .filter(|call| call.method == "POST" && call.path.ends_with("/wake"))
            .count()
    };
    let asked = wakes();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(wakes(), asked, "a lasting refusal is not asked again until Try again");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_repository_start_says_the_words_of_a_project_start() {
    let dir = Scratch::new("start-refused");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    for (status, code) in [
        (429, "cloud_trial_limit"),
        (429, "cloud_daily_starts"),
        (409, "github_connection_required"),
        (403, "cloud_not_enabled"),
    ] {
        gateway.refuse(Some((status, code)));
        let refused = project_start::start(&machines, &cloud, &settings, &start(SESSION_7)).await;
        assert_eq!(
            refused,
            Err(words::refusal(status, code).expect("words").into()),
            "{code}"
        );
    }
}

/// An organization that may start no machine says so on the list, before anyone picks Cloud. Its machines stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_that_says_cloud_is_off_closes_cloud_and_keeps_the_machines() {
    let dir = Scratch::new("list-off");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_6))
        .await
        .expect("started");
    gateway.say_unavailable(Some("cloud_not_enabled"));
    cloud.sync().await.expect("listed");
    let availability = cloud.account().await.availability;
    assert!(!availability.available);
    assert_eq!(availability.reason.as_deref(), Some("not_enabled"));
    assert_eq!(
        machines.cloud().len(),
        1,
        "a session there can still be read and deleted"
    );
    // Turned on again: the next list opens Cloud.
    gateway.say_unavailable(None);
    cloud.sync().await.expect("listed");
    assert!(cloud.account().await.availability.available);
}

/// The session's Cloud panel: its share link and its desktop come from Gateway, for this session's machine only. Its
/// ports and Preview run over SSH, which this test does not cover.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_cloud_panel_shares_a_port_and_the_desktop_through_gateway() {
    let dir = Scratch::new("panel");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_6))
        .await
        .expect("started");
    let id = only(&machines).id;

    let link = cloud.share(&id, 3000).await.expect("a share link");
    assert!(link.starts_with("http"), "{link}");
    let screen = cloud.desktop(&id).await.expect("the desktop");
    assert!(screen.starts_with("http"), "{screen}");
    assert_ne!(link, screen);
    let links: Vec<String> = gateway
        .calls()
        .iter()
        .filter(|call| call.path.ends_with("/links"))
        .map(|call| format!("{} {}", call.method, call.path))
        .collect();
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(
        links.iter().all(|call| call.starts_with("POST ") && call.contains(&id)),
        "{links:?}"
    );

    // A machine that is not this person's is refused, and nothing reaches Gateway for it.
    let before = gateway.calls().len();
    assert!(cloud.share("cm_someone_else", 3000).await.is_err());
    assert!(cloud.desktop("cm_someone_else").await.is_err());
    assert_eq!(gateway.calls().len(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_list_follows_gateway_and_a_session_ends_with_its_machine() {
    let dir = Scratch::new("list");
    let (_boat, gateway) = rig().await;
    let (laptop, laptop_env, laptop_cloud, _) = device(dir.path(), &gateway, LAPTOP);
    let (desktop, desktop_env, desktop_cloud, _) = device(dir.path(), &gateway, DESKTOP);
    let desktop_settings = move || desktop_env.settings();
    let plan = start(SESSION_3);
    project_start::start(&desktop, &desktop_cloud, &desktop_settings, &plan)
        .await
        .expect("started on the other device");
    let session = plan.run.session().expect("Gateway's session");

    // The laptop lists the session made on the other device once Gateway is asked.
    laptop_cloud.sync().await.expect("listed");
    assert!(laptop_env.saw("cloud:machines"));
    let listed = only(&laptop);
    assert_eq!(listed.info.session_id.as_deref(), Some(session.as_str()));

    // Archiving it there (forced: nothing to check on a machine in memory) deletes the machine everywhere.
    let ended = end_session(&desktop, &desktop_cloud, &listed.id, words::End::Archive, true).await;
    assert_eq!(ended, Ok(Ended::Gone));
    assert!(desktop.cloud().is_empty());
    laptop_cloud.sync().await.expect("listed");
    assert!(laptop.cloud().is_empty(), "forgotten on the laptop at its next look");
}

/// A machine that never ran (queued here: Nexus has no room) holds no work. Ending its session deletes it at once,
/// without waking it to look for unpushed commits, which would wait for a machine that cannot come up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ending_a_queued_session_deletes_its_machine_without_waking_it() {
    let dir = Scratch::new("end-queued");
    let boat = FakeBoat::start(Config::default()).await.expect("the fake boat");
    let gateway = FakeGateway::start(GatewayConfig {
        tokens: vec![LAPTOP.into()],
        boat_url: boat.url(),
        boat_key: "boat_fake".into(),
        capacity: Some(0),
    })
    .await
    .expect("the fake Gateway");
    let (machines, _env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let queued = start(SESSION_8);
    let made = cloud
        .start_session(&project_start::ask(&queued, &queued.run))
        .await
        .expect("a queued session")
        .machine
        .expect("its machine");
    assert_eq!(made.cloud.as_ref().map(|info| info.state), Some(CloudState::Queued));

    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        end_session(&machines, &cloud, &made.machine.id, words::End::Delete, false),
    )
    .await
    .expect("End does not wait for the machine to wake");
    assert_eq!(ended, Ok(Ended::Gone));
    assert!(machines.cloud().is_empty());
    assert_eq!(host.opened.load(Ordering::SeqCst), 0, "the machine was never reached");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refusals_and_a_failed_step_say_why_and_try_again_resumes() {
    let dir = Scratch::new("errors");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = {
        let env = env.clone();
        move || env.settings()
    };

    // Gateway's refusals, in the Nexus app's words; no machine is made.
    gateway.refuse(Some((503, "cloud_unavailable")));
    let refused = project_start::start(&machines, &cloud, &settings, &start(SESSION_4)).await;
    assert_eq!(
        refused,
        Err("Cloud machines aren't available on this Nexus yet.".into())
    );
    gateway.refuse(Some((402, "budget_exceeded")));
    let refused = project_start::start(&machines, &cloud, &settings, &start(SESSION_4)).await;
    assert_eq!(
        refused,
        Err("Your cloud budget or hours can't cover this start. Ask an admin for help.".into())
    );
    gateway.refuse(None);
    assert!(machines.cloud().is_empty());

    // The install fails: the step says why, the session's page shows it with Try again.
    host.up.store(false, Ordering::SeqCst);
    let failed = project_start::start(&machines, &cloud, &settings, &start(SESSION_4)).await;
    assert_eq!(failed, Err("Could not install nexus-host: the download failed.".into()));
    let machine = only(&machines);
    let progress = machine.progress.clone().expect("the failed step");
    assert_eq!((progress.step, progress.error.is_some()), (CloudStep::Install, true));
    let coming = words::coming(&machine, now()).expect("the machine's card");
    assert_eq!(coming.title, "The machine did not start");
    assert_eq!(
        coming.failed.as_deref(),
        Some("Could not install nexus-host: the download failed.")
    );

    // Try again: the same session resumes its machine from the step that failed.
    host.up.store(true, Ordering::SeqCst);
    let plan = start(SESSION_4);
    let made = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert!(made.is_ok(), "{made:?}");
    assert_eq!(
        made.as_ref().ok().cloned(),
        plan.thread(),
        "the session Gateway started"
    );
    assert_eq!(machines.cloud().len(), 1, "the same machine");

    // Signed out: the machines end here, and a start says to sign in.
    env.sign_in(&gateway, None);
    let signed_out = project_start::start(&machines, &cloud, &settings, &start(SESSION_5)).await;
    assert_eq!(signed_out, Err("Sign in to Nexus to use your cloud machine.".into()));
    assert!(machines.cloud().is_empty());
}

/// Message `text`, typed while the session started.
fn typed(text: &str) -> Message {
    Message {
        text: text.into(),
        ..Message::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn messages_typed_while_it_starts_follow_the_first_in_order_once() {
    let dir = Scratch::new("waiting");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    let sent = || host.host.lock().map(|host| host.sent.clone()).unwrap_or_default();

    let start = start(SESSION_6);
    for text in ["And the docs", "And the changelog"] {
        assert!(matches!(start.waiting.push(typed(text)), Push::Queued));
    }
    let made = project_start::start(&machines, &cloud, &settings, &start).await;
    assert_eq!(
        made.as_ref().ok().cloned(),
        start.thread(),
        "the session Gateway started"
    );
    // The first message made the session; the others followed it, in order.
    assert_eq!(sent(), ["And the docs", "And the changelog"]);
    assert!(!start.waiting.is_open());

    // A retry sends none of them again, and a message after the start comes back to be sent as any message is.
    let again = project_start::start(&machines, &cloud, &settings, &start).await;
    assert_eq!(again, made);
    assert_eq!(sent().len(), 2);
    assert!(matches!(start.waiting.push(typed("late")), Push::Late(_)));
}

/// A message the host refuses goes back first, and Try again (the same start) sends every message once, in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_waiting_message_is_sent_once_on_try_again() {
    let dir = Scratch::new("waiting-retry");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    let sent = || host.host.lock().map(|host| host.sent.clone()).unwrap_or_default();

    let start = start(SESSION_8);
    for text in ["And the docs", "And the changelog"] {
        assert!(matches!(start.waiting.push(typed(text)), Push::Queued));
    }
    host.host.lock().expect("the host").refuse_send = Some(0);
    let failed = project_start::start(&machines, &cloud, &settings, &start).await;
    assert_eq!(failed, Err("The host refused the message.".into()));
    assert!(sent().is_empty());
    // Both still wait, the refused one first: the person can Edit them or Try again.
    let waiting: Vec<String> = start.waiting.texts().into_iter().map(|(_, text)| text).collect();
    assert_eq!(waiting, ["And the docs", "And the changelog"]);

    let made = project_start::start(&machines, &cloud, &settings, &start).await;
    assert_eq!(made.ok(), start.thread(), "the session Gateway started");
    assert_eq!(sent(), ["And the docs", "And the changelog"]);
}

/// A start's files go once: Try again sends only the messages that waited.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_starts_files_go_once_across_try_again() {
    let dir = Scratch::new("files-once");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    let mut plan = start(SESSION_6);
    plan.new.attachments.files.push(file("notes.txt"));
    assert!(matches!(plan.waiting.push(typed("And the docs")), Push::Queued));
    // The host takes the files and refuses the message after them.
    host.host.lock().expect("the host").refuse_send = Some(1);
    let failed = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert_eq!(failed, Err("The host refused the message.".into()));
    assert_eq!(
        host.host.lock().expect("the host").files_sent.len(),
        1,
        "the files went before the refused message"
    );

    // Try again: the files went already, so only the message goes.
    let made = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert_eq!(made.ok(), plan.thread(), "the session Gateway started");
    let host = host.host.lock().expect("the host");
    assert_eq!(host.files_sent.len(), 1, "the files went once: {:?}", host.files_sent);
    assert_eq!(host.sent, ["And the docs"]);
}

/// A replacement session gets the start's files once: Gateway ended the first session, so Try again starts a new one,
/// and its thread gets the files that the first session got.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replacement_session_gets_the_starts_files_once() {
    let dir = Scratch::new("files-replacement");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    let sent = || host.host.lock().map(|host| host.files_sent.clone()).unwrap_or_default();

    // Session 1 gets the start's files.
    let mut plan = start(SESSION_6);
    plan.new.attachments.files.push(file("notes.txt"));
    let first = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert!(first.is_ok(), "{first:?}");
    let thread = plan.thread().expect("session 1's thread");
    let session = plan.run.session().expect("Gateway's session");
    let files = sent();
    assert_eq!(files.len(), 1, "the files went to session 1: {files:?}");
    assert_eq!(files[0]["threadId"].as_str(), Some(thread.as_str()));

    // Gateway ends session 1.
    cloud
        .stop_gateway_session(&session)
        .await
        .expect("Gateway stops the session");

    // Try again with the same key asks for the ended session: it says so, and starts nothing.
    let ended = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert_eq!(ended, Err("The session ended before it started.".into()));
    assert_eq!(sent().len(), 1, "no new session got the files yet");

    // Try again: a new key, a new session, and its thread gets the files once.
    let made = project_start::start(&machines, &cloud, &settings, &plan).await;
    assert!(made.is_ok(), "{made:?}");
    let replacement = plan.thread().expect("session 2's thread");
    assert_ne!(replacement, thread, "a new session on its own machine");
    let files = sent();
    assert_eq!(files.len(), 2, "the replacement session got the files: {files:?}");
    assert_eq!(files[1]["threadId"].as_str(), Some(replacement.as_str()));
}

/// A message being rewritten in the composer when the session is made waits, with those after it: the start sends what
/// is ahead of it, waits for the Save, then sends the new words, in order.
#[tokio::test]
async fn the_start_waits_for_a_message_being_rewritten() {
    let waiting = Waiting::default();
    for text in ["one", "two", "three"] {
        assert!(matches!(waiting.push(typed(text)), Push::Queued));
    }
    let id = waiting.texts()[1].0;
    let (hold, _) = super::waiting::Hold::new(waiting.clone(), id).expect("two waits");
    let sent = std::sync::Arc::new(Mutex::new(Vec::new()));
    let sending = {
        let (waiting, sent) = (waiting.clone(), sent.clone());
        tokio::spawn(async move {
            super::send_each(&waiting, |message| {
                sent.lock().expect("sent").push(message.text.clone());
                async { Ok(()) }
            })
            .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(
        *sent.lock().expect("sent"),
        ["one"],
        "two and three wait for the rewrite"
    );
    assert!(!sending.is_finished());
    assert!(hold.save("two, rewritten".into(), Default::default()));
    assert_eq!(sending.await.expect("joined"), Ok(()));
    assert_eq!(*sent.lock().expect("sent"), ["one", "two, rewritten", "three"]);
}

/// A message that may have reached a host that does not keep ids is not put back: the error says to look in the
/// session. Any other failure puts it back first, with the same id, so its next send reaches the agent once.
#[tokio::test]
async fn a_message_that_may_have_arrived_is_not_sent_again_but_a_refusal_is() {
    use crate::send_once::Failed;
    use nexus_remote::CallError;
    let waiting = Waiting::default();
    for text in ["one", "two"] {
        assert!(matches!(waiting.push(typed(text)), Push::Queued));
    }
    let tried = Mutex::new(Vec::new());
    let lost = super::send_each(&waiting, |message| {
        tried.lock().expect("tried").push(message.text.clone());
        async {
            Err(Failed {
                error: CallError::MaybeApplied("Lost the connection to the machine.".into()),
                keeps_ids: false,
            })
        }
    })
    .await;
    assert!(lost.is_err_and(|error| error.contains("may have reached")));
    // Sent once, and "two" waits for the next send, "one" is not put back.
    assert_eq!(*tried.lock().expect("tried"), ["one"]);
    let left: Vec<String> = waiting.texts().into_iter().map(|(_, text)| text).collect();
    assert_eq!(left, ["two"]);

    let two = waiting.next().expect("two");
    let id = two.send_id.clone();
    assert!(id.starts_with("m_"), "{id}");
    waiting.put_back(two);
    let refused = super::send_each(&waiting, |_| async {
        Err(Failed {
            error: CallError::Refused("The host refused the message.".into()),
            keeps_ids: false,
        })
    })
    .await;
    assert_eq!(refused, Err("The host refused the message.".into()));
    let back = waiting.next().expect("a refused message goes back");
    assert_eq!(
        (back.text.as_str(), back.send_id.as_str()),
        ("two", id.as_str()),
        "with its id"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ended_start_makes_no_session_and_sends_nothing() {
    let dir = Scratch::new("ended");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    let start = start(SESSION_7);
    assert!(matches!(start.waiting.push(typed("And the docs")), Push::Queued));
    start.waiting.end();
    let made = project_start::start(&machines, &cloud, &settings, &start).await;
    assert_eq!(made, Err("The session was ended.".into()));
    assert!(
        !gateway
            .calls()
            .iter()
            .any(|call| call.method == "POST" && call.path == "/sessions"),
        "no session is made for a start the person ended"
    );
    let host = host.host.lock().expect("the host");
    assert!(host.sent.is_empty());
    assert!(host.threads.is_empty());
}

#[test]
fn a_start_is_stuck_only_after_the_machines_own_wait_in_each_step() {
    use super::Step::{Booting, Connecting, Queued};
    let limit = super::STUCK;
    let start = std::time::Instant::now();
    let mut deadline = super::Deadline::default();
    // Queued, it waits as long as it must.
    assert!(!deadline.passed(Queued, start, limit));
    assert!(!deadline.passed(Queued, start + limit * 2, limit));
    // Out of the queue, the clock runs from then.
    let left = start + limit * 2;
    assert!(!deadline.passed(Booting, left, limit));
    assert!(!deadline.passed(Booting, left + limit - Duration::from_secs(1), limit));
    assert!(deadline.passed(Booting, left + limit, limit));
    // Queued again, it starts over.
    assert!(!deadline.passed(Queued, left + limit, limit));
    assert!(!deadline.passed(Booting, left + limit * 2, limit));
    // Once the machine runs, connecting gets the whole wait of its own.
    let ran = left + limit * 2 + limit - Duration::from_secs(1);
    assert!(!deadline.passed(Connecting, ran, limit));
    assert!(!deadline.passed(Connecting, ran + limit - Duration::from_secs(1), limit));
    assert!(deadline.passed(Connecting, ran + limit, limit));
}

#[test]
fn a_machine_that_boots_in_four_minutes_starts_and_a_stuck_start_names_the_real_wait() {
    use super::Step::{Booting, Connecting};
    // The machine's own wait is the start's: the bring-up and the connect give up first, and say why.
    assert!(super::STUCK >= nexus_cloud::link::WAKE_DEADLINE);
    // A boot between the old limit (3 minutes) and the machine's own (5 minutes) is not a failure.
    let left = std::time::Instant::now();
    let mut deadline = super::Deadline::default();
    assert!(!deadline.passed(Booting, left, super::STUCK));
    assert!(!deadline.passed(Booting, left + Duration::from_secs(4 * 60), super::STUCK));
    assert_eq!(
        super::stuck_error(Booting),
        "The machine did not start within 5 minutes."
    );
    assert_eq!(
        super::stuck_error(Connecting),
        "The machine started, but Nexus did not connect to it within 5 minutes."
    );
}

#[test]
fn a_machine_reads_in_the_nexus_desktop_words() {
    let info = |state: CloudState| CloudInfo {
        provider: "boat".into(),
        size: "default".into(),
        vcpu: None,
        memory_gb: None,
        state,
        error: None,
        sleeping_since: None,
        session_id: Some("t_1".into()),
        title: Some("Fix the login".into()),
        queued_until: None,
        stop_reason: None,
        repo: None,
        thread_id: None,
    };
    let label = |info: &CloudInfo, status: &Status| words::cloud_view(info, status, now()).label;
    assert_eq!(label(&info(CloudState::Creating), &Status::Closed), "Creating…");
    assert_eq!(label(&info(CloudState::Starting), &Status::Closed), "Waking…");
    assert_eq!(label(&info(CloudState::Stopping), &Status::Closed), "Going to sleep…");
    assert_eq!(label(&info(CloudState::Ready), &Status::Closed), "Offline");
    assert_eq!(label(&info(CloudState::Gone), &Status::Closed), "Deleted");
    let mut queued = info(CloudState::Queued);
    queued.queued_until = Some(now() + 150_000);
    assert_eq!(
        words::cloud_view(&queued, &Status::Closed, now()).detail.as_deref(),
        Some("Waiting for a machine (about 3 min)")
    );
    let mut resizing = info(CloudState::Starting);
    resizing.stop_reason = Some("resize".into());
    assert_eq!(label(&resizing, &Status::Closed), "Restarting on a bigger machine");
    let mut failed = info(CloudState::Failed);
    failed.error = Some("no capacity".into());
    let view = words::cloud_view(&failed, &Status::Closed, now());
    assert_eq!(
        (view.detail.as_deref(), view.action),
        (Some("no capacity"), Some(Action::Retry))
    );

    let progress = CloudProgress {
        machine: "cm_1".into(),
        step: CloudStep::Ssh,
        detail: None,
        error: None,
        code: None,
        wake: false,
    };
    let view = |info: CloudInfo, progress: Option<CloudProgress>| CloudView {
        id: "cm_1".into(),
        info,
        status: Status::Closed,
        progress,
        read: false,
    };
    let busy = |text: &str| StartLine::Busy(text.into());

    // The one line above the composer while a new session's machine comes up: its step, in short.
    let creating = view(info(CloudState::Creating), Some(progress.clone()));
    assert_eq!(
        words::start_line(Some(&creating), None, false, now()),
        busy("Starting a machine · Connecting")
    );
    assert_eq!(words::start_line(None, None, false, now()), busy("Starting a machine"));
    // Queued: the queue's line, with its wait.
    let waiting = view(queued, None);
    assert_eq!(
        words::start_line(Some(&waiting), None, false, now()),
        busy("Waiting for a machine (about 3 min)")
    );
    // Running: Gateway starts the session there.
    let ready = CloudProgress {
        step: CloudStep::Ready,
        ..progress.clone()
    };
    let running = view(info(CloudState::Ready), Some(ready));
    assert_eq!(words::machine_line(&running, now()), None);
    assert_eq!(
        words::start_line(Some(&running), None, false, now()),
        busy("Starting the session")
    );
    // Once the host reports its running step, the line names it, even before this app saw the machine run.
    assert_eq!(
        words::with_step(words::start_line(None, None, false, now()), Some("Running the setup")),
        busy("Starting the session · Running the setup")
    );
    // A failed step says why; so does a start that failed after it.
    let broken = CloudProgress {
        step: CloudStep::Install,
        error: Some("Could not install nexus-host: the download failed.".into()),
        ..progress.clone()
    };
    let broken = view(info(CloudState::Creating), Some(broken));
    assert_eq!(
        words::start_line(Some(&broken), None, false, now()),
        StartLine::Failed("Could not install nexus-host: the download failed.".into())
    );
    assert_eq!(
        words::start_line(
            Some(&running),
            Some(super::stuck_error(super::Step::Booting).as_str()),
            false,
            now()
        ),
        StartLine::Failed("The machine did not start within 5 minutes.".into())
    );
    // After a restart, until its machine is reached: one that still comes up says its step.
    assert_eq!(words::start_line(None, None, true, now()), busy(words::RECONNECTING));
    assert_eq!(
        words::start_line(Some(&running), None, true, now()),
        busy(words::RECONNECTING)
    );
    assert_eq!(
        words::start_line(Some(&creating), None, true, now()),
        words::start_line(Some(&creating), None, false, now())
    );
    // Asleep with nothing waking it: no line at all, the session reads as it was.
    assert_eq!(
        words::machine_line(&view(info(CloudState::Sleeping), None), now()),
        None
    );
    // A wake (the person typed or sent) shows its own title with the step.
    let waking = view(info(CloudState::Sleeping), Some(progress.clone()));
    assert_eq!(
        words::machine_line(&waking, now()),
        Some(busy("Waking the machine · Connecting"))
    );
    assert_eq!(words::step_line(CloudStep::Connect), "Starting Nexus");
}

/// A start waiting out an error that heals reads as busy, never as the red failure with Gateway's raw code.
#[test]
fn a_start_that_waits_out_an_error_reads_as_reconnecting() {
    let machine = CloudView {
        id: "cm_1".into(),
        info: machine_info(CloudState::Creating),
        status: Status::Unreachable {
            error: "HTTP 502".into(),
            retry_in_secs: 4,
        },
        progress: Some(CloudProgress {
            machine: "cm_1".into(),
            step: CloudStep::Connect,
            detail: Some(RECONNECTING.into()),
            error: None,
            code: None,
            wake: false,
        }),
        read: false,
    };
    assert_eq!(
        words::machine_line(&machine, now()),
        Some(StartLine::Busy("Starting a machine · Reconnecting".into()))
    );
}

/// The reported bug: a session whose machine ran read "Starting a machine" after a reconnect or a wake.
#[test]
fn a_running_or_waking_machine_never_reads_as_a_new_one() {
    let step = |wake| CloudProgress {
        machine: "cm_1".into(),
        step: CloudStep::Ssh,
        detail: None,
        error: None,
        code: None,
        wake,
    };
    let view = |state, status: Status, progress| CloudView {
        id: "cm_1".into(),
        info: machine_info(state),
        status,
        progress,
        read: false,
    };
    let connected = Status::Connected {
        host: nexus_workbench::api::HostInfo {
            version: "1.0.0".into(),
            protocol: PROTOCOL,
            machine: "cloud".into(),
            org: None,
            features: Vec::new(),
        },
        update: None,
    };
    // A wake's later steps: the provider says Starting now, and the title stays the wake's.
    let waking = view(CloudState::Starting, Status::Closed, Some(step(true)));
    assert_eq!(
        words::machine_line(&waking, now()),
        Some(StartLine::Busy("Waking the machine · Connecting".into()))
    );
    // A connected link is the truth: a step still kept, or Gateway's late "starting", shows nothing.
    let live = view(CloudState::Starting, connected.clone(), Some(step(false)));
    assert_eq!(words::machine_line(&live, now()), None);
    assert_eq!(words::cloud_view(&live.info, &connected, now()).label, "Ready");
}

/// A cloud error reads in plain words: Gateway's code first, never transport or parser noise, the app's own sentence
/// kept. The start line, a failed machine and an offline machine all read it so, never in ssh's words.
#[test]
fn a_cloud_error_reads_in_plain_words_everywhere_it_shows() {
    use words::{CANT_REACH, cloud_error};
    let busy = words::refusal(0, "cloud_busy").expect("words for cloud_busy");
    assert_eq!(cloud_error(Some("cloud_busy"), "HTTP 429"), busy);
    for noise in [
        "HTTP 502",
        "sandbox_not_ready",
        "The cloud provider refused: sandbox_unreachable.",
        "connection reset by peer (os error 104)",
        "missing field `uploadId` at line 1 column 20",
        "The server's answer was lost.",
        "Nexus Gateway is unreachable: error sending request",
        "",
    ] {
        assert_eq!(cloud_error(None, noise), CANT_REACH, "{noise:?}");
    }
    let expired = "The machine's disk expired after 14 days asleep, so it cannot be woken.";
    assert_eq!(cloud_error(None, expired), expired);

    let view = |state, status: Status, error: Option<&str>| CloudView {
        id: "cm_1".into(),
        info: machine_info(state),
        status,
        progress: error.map(|error| CloudProgress {
            machine: "cm_1".into(),
            step: CloudStep::Start,
            detail: None,
            error: Some(error.into()),
            code: None,
            wake: false,
        }),
        read: false,
    };
    let failed_step = view(CloudState::Creating, Status::Closed, Some("HTTP 502"));
    assert_eq!(
        words::machine_line(&failed_step, now()),
        Some(StartLine::Failed(CANT_REACH.into()))
    );
    let mut failed = machine_info(CloudState::Failed);
    failed.error = Some("sandbox_unreachable".into());
    assert_eq!(
        words::cloud_view(&failed, &Status::Closed, now()).detail.as_deref(),
        Some(CANT_REACH)
    );
    // Offline: not "The server is up but not taking SSH connections".
    let refused = Status::Unreachable {
        error: "connection refused".into(),
        retry_in_secs: 5,
    };
    let offline = words::cloud_view(&machine_info(CloudState::Ready), &refused, now());
    assert_eq!(
        (offline.label, offline.detail.as_deref()),
        ("Offline", Some(CANT_REACH))
    );
    // The cloud host is set up in the start's own steps: no "the first time takes a minute".
    let connecting = Status::Connecting { attempt: 1 };
    assert_eq!(
        words::cloud_view(&machine_info(CloudState::Ready), &connecting, now()).detail,
        None
    );
}

#[test]
fn the_setup_the_repositories_and_the_endings_read_as_in_the_nexus_app() {
    assert_eq!(
        words::missing(
            SessionAgent::Claude,
            words::Start {
                via: Via::Subscription,
                repository: true
            },
            false,
            true
        ),
        vec![words::Check::Claude]
    );
    assert_eq!(
        words::missing(
            SessionAgent::Codex,
            words::Start {
                via: Via::Nexus,
                repository: true
            },
            false,
            false
        ),
        vec![words::Check::Github]
    );
    // Codex on the ChatGPT plan runs: its machine signs in with Codex's device code.
    assert!(!words::plan_refused(SessionAgent::Codex, Via::Subscription));
    assert!(!words::plan_refused(SessionAgent::Claude, Via::Subscription));
    // Antigravity runs on its Google AI plan only, whose sign-in stays here: never on Cloud, and no Claude step for it.
    for via in [Via::Subscription, Via::Nexus] {
        assert!(words::plan_refused(SessionAgent::Antigravity, via), "{via:?}");
    }
    assert_eq!(
        words::missing(
            SessionAgent::Antigravity,
            words::Start {
                via: Via::Nexus,
                repository: false
            },
            false,
            false
        ),
        vec![]
    );
    let line = |agent, via| words::plan_refused_line(agent, via).unwrap_or_default();
    assert!(line(SessionAgent::Antigravity, Via::Subscription).starts_with("Antigravity doesn't run on Cloud."));
    assert_eq!(words::plan_refused_line(SessionAgent::Codex, Via::Subscription), None);
    assert_eq!(words::plan_refused_line(SessionAgent::Codex, Via::Nexus), None);
    assert_eq!(words::plan_refused_line(SessionAgent::Claude, Via::Subscription), None);
    assert_eq!(words::session_title("  \n"), "Cloud session");
    assert_eq!(words::session_title(&"x".repeat(100)).chars().count(), 80);
    let repo = |name: &str, pushed: Option<i64>| CloudRepo {
        name: name.into(),
        url: String::new(),
        private: false,
        pushed_at: pushed,
    };
    let picked = words::pick_repos(
        &[repo("org/old", Some(1)), repo("me/new", Some(9)), repo("me/api", None)],
        "me/",
    );
    assert_eq!(
        picked.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["me/new", "me/api"]
    );
    assert_eq!(
        words::unpushed_text("Fix", &["~/nexus-worktrees/a".into()], End::Archive),
        "\u{201c}Fix\u{201d} has commits that aren\u{2019}t on GitHub: ~/nexus-worktrees/a. Archiving deletes its \
         machine and them."
    );
    assert_eq!(words::ended_text("Fix", End::Delete), "Deleted \u{201c}Fix\u{201d}");
    assert_eq!(words::counts_line((1, 2)), "1 session running, 2 asleep");
    assert_eq!(words::panel_tip("Asleep"), "Cloud · Asleep. Preview, share and watch");
    assert_eq!(words::panel_waiting("Asleep"), "Cloud is asleep");
    assert_eq!(
        words::shared_line(3000, true),
        "Link copied. Anyone with the link can open port 3000."
    );
    assert_eq!(
        words::shared_line(3000, false),
        "Anyone with the link can open port 3000."
    );
    assert_eq!(
        words::unavailable_line(Some("not_allowed")),
        "Your role in this organization can't use cloud machines. Ask an admin if you need one."
    );
    // A 403 reads by its code: the organization's switch, or the person's role.
    assert_eq!(
        words::unavailable_line(Some("not_enabled")),
        "Cloud machines aren't turned on for this organization yet."
    );
    assert_eq!(
        words::refusal(403, "cloud_not_enabled"),
        Some("Cloud machines aren't turned on here yet. Ask an admin if you need one.")
    );
    assert_eq!(
        words::refusal(403, "forbidden"),
        Some("Your role can't use cloud machines. Ask an admin if you need one.")
    );
    assert_eq!(
        words::token_warning(Some(0), 340 * 86_400_000).as_deref(),
        Some("Expires in 25 days, make a new one.")
    );
}

/// The GitHub step is done once the person connected the `github` connector: no token is kept on this computer, and
/// Settings › Cloud says where the sign-in lives.
#[tokio::test]
async fn a_person_who_connected_the_github_connector_has_the_github_step_done() {
    let dir = Scratch::new("github-step");
    let (_boat, gateway) = rig().await;
    gateway.set_connections(vec![serde_json::json!({
        "connector": "github", "scope": "user", "account": "a1", "name": "ada", "status": "active"
    })]);
    let (_machines, _env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let account = cloud.account().await.github;
    assert!(account.connected, "the connection alone connects it");
    assert_eq!(
        words::github_step_line(account.user.as_deref(), account.via.as_deref()),
        "Connected through the GitHub connector as @ada"
    );
    let start = words::Start {
        via: Via::Nexus,
        repository: true,
    };
    assert_eq!(
        words::missing(SessionAgent::Codex, start, false, account.connected),
        vec![],
        "a start with a repository needs no GitHub step"
    );
    // A sign-in this computer saved reads as it always did.
    assert_eq!(
        words::github_step_line(Some("octo"), Some("local")),
        "Signed in as @octo"
    );
    assert_eq!(
        words::github_step_line(None, Some("connector")),
        "Connected through the GitHub connector"
    );
    assert_eq!(words::github_step_line(None, None), "Signed in");
}

/// The setup card asks only for the sign-ins this start needs: Claude when the person's own plan sends its token to the
/// machine, GitHub when the start has a repository.
#[test]
fn the_setup_asks_only_for_the_sign_ins_this_start_needs() {
    let start = |via, repository| words::Start { via, repository };
    let claude = SessionAgent::Claude;
    // Nexus credits pay on the machine: it gets no plan sign-in, so no Claude step, whatever this computer saved.
    assert_eq!(words::missing(claude, start(Via::Nexus, true), false, true), vec![]);
    assert_eq!(words::missing(claude, start(Via::Nexus, false), false, false), vec![]);
    // A repository start without GitHub still asks for GitHub.
    assert_eq!(
        words::missing(claude, start(Via::Nexus, true), false, false),
        vec![words::Check::Github]
    );
    // The person's own plan sends the Claude token, so the step shows while this computer has none.
    assert_eq!(
        words::missing(claude, start(Via::Subscription, false), false, true),
        vec![words::Check::Claude]
    );
    // No repository: no GitHub step, and once the token is saved the plan start needs nothing more.
    assert_eq!(
        words::missing(claude, start(Via::Subscription, false), true, false),
        vec![]
    );
    // GitHub only when the start has a repository, and only while this computer has no GitHub sign-in.
    assert_eq!(
        words::missing(claude, start(Via::Subscription, true), true, false),
        vec![words::Check::Github]
    );
    assert_eq!(
        words::missing(claude, start(Via::Subscription, true), true, true),
        vec![]
    );
    // Nexus's own agent sends no plan sign-in to the machine: no Claude step, on either route.
    assert_eq!(
        words::missing(SessionAgent::Nexus, start(Via::Subscription, true), false, false),
        vec![words::Check::Github]
    );
}

/// Gateway's start names a repository `owner/name`: a URL or a short name becomes that, and anything else names none.
#[test]
fn a_start_names_the_repository_as_owner_and_name() {
    for (text, name) in [
        ("https://github.com/acme/api", Some("acme/api")),
        ("https://github.com/acme/api.git", Some("acme/api")),
        ("git@github.com:acme/api", Some("acme/api")),
        (" acme/api/ ", Some("acme/api")),
        ("acme", None),
        ("https://github.com/acme", None),
        ("acme/api/extra", None),
        ("", None),
    ] {
        assert_eq!(repo_name(text).as_deref(), name, "{text:?}");
    }
}

/// Every start goes through Gateway's sessions: the picked repository, or an empty workspace when none was picked.
#[test]
fn a_start_runs_on_the_picked_repository_or_an_empty_workspace() {
    let plan = start(SESSION_1);
    let body = |repo: &str| project_start::ask(&plan, &crate::cloud::run_of(repo)).body();
    let repo = body("https://github.com/acme/api");
    assert_eq!(repo["repo"], "acme/api");
    assert!(repo.get("projectId").is_none(), "no Gateway project");
    assert_eq!(
        body("https://github.com/acme/api.git")["repo"],
        "acme/api",
        "a clone URL is the same repository"
    );
    for none in ["", "  "] {
        let empty = body(none);
        assert!(empty.get("repo").is_none(), "{none:?}");
        assert!(empty.get("projectId").is_none(), "{none:?}");
    }
    assert_eq!(
        body("acme/api/extra")["repo"],
        "acme/api/extra",
        "a text that names no repository goes as the person gave it"
    );
}

/// The person's message `seq`, as its machine logs it: one block each (consecutive answer text joins into one).
fn said(seq: i64) -> Value {
    serde_json::json!({ "kind": "user", "text": format!("Step {seq}") })
}

/// Machine `id` (made on `made_on`) sleeps, and the laptop has listed it asleep from Gateway.
async fn asleep_on_the_laptop(id: &str, made_on: &Cloud, laptop: &Arc<Machines>, laptop_cloud: &Cloud) {
    made_on.sleep(id).await.expect("asleep");
    for _ in 0..100 {
        laptop_cloud.sync().await.expect("listed");
        if laptop
            .cloud()
            .first()
            .is_some_and(|machine| machine.info.state == CloudState::Sleeping)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the laptop never saw the machine asleep");
}

/// The history calls the fake Gateway answered, as their queries.
fn history_reads(gateway: &FakeGateway, id: &str, thread: &str) -> Vec<String> {
    let path = format!("/{id}/history/{thread}/events");
    gateway
        .calls()
        .into_iter()
        .filter(|call| call.method == "GET" && call.path == path)
        .map(|call| call.query)
        .collect()
}

/// A sleeping session opens on another device from Gateway's history, without waking its machine; it scrolls
/// back through Gateway, shows a placeholder for an event Gateway did not keep, and once the machine is awake again its
/// own events join with no event twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sleeping_session_opens_from_gateways_history_on_another_device() {
    let dir = Scratch::new("history");
    let (boat, gateway) = rig().await;
    let (desktop, desktop_env, desktop_cloud, _) = device(dir.path(), &gateway, DESKTOP);
    let (laptop, _laptop_env, laptop_cloud, laptop_host) = device(dir.path(), &gateway, LAPTOP);
    let desktop_settings = move || desktop_env.settings();
    project_start::start(&desktop, &desktop_cloud, &desktop_settings, &start(SESSION_7))
        .await
        .expect("started on the other device");
    let id = only(&desktop).id;
    asleep_on_the_laptop(&id, &desktop_cloud, &laptop, &laptop_cloud).await;
    let boat_id = gateway.boat_id(&id).expect("its boat machine");

    // The machine logged 652 events; Gateway holds the first 650, and did not keep 640's body.
    for seq in 1..=652 {
        laptop_host.push_event(SESSION_7, said(seq));
    }
    let bodies: Vec<(i64, String)> = (1..=650).map(|seq| (seq, said(seq).to_string())).collect();
    let stored: Vec<(i64, i64, Option<&str>)> = bodies
        .iter()
        .map(|(seq, body)| (*seq, *seq, (*seq != 640).then_some(body.as_str())))
        .collect();
    gateway.store_history(&id, SESSION_7, &stored);

    // Opening reads Gateway's latest page: 500 events, with more before them. Gateway answers late, so the read is
    // seen in flight however fast the runner is.
    gateway.delay(Some(Duration::from_millis(300)));
    assert!(laptop.transcript(&id, SESSION_7, false).is_none(), "on its way");
    assert_eq!(laptop.history(&id, SESSION_7), Some(HistoryRead::Reading));
    until("Gateway's page", || laptop.transcript(&id, SESSION_7, false).is_some()).await;
    gateway.delay(None);
    let Some(Ok(latest)) = laptop.transcript(&id, SESSION_7, false) else {
        panic!("the session reads");
    };
    assert_eq!(laptop.history(&id, SESSION_7), Some(HistoryRead::Kept));
    assert_eq!((latest.start, latest.last, latest.more), (Some(151), 650, true));
    assert_eq!(
        latest.blocks.iter().filter(|block| **block == Block::Omitted).count(),
        1
    );
    assert_eq!(latest.blocks.len(), 500);
    assert_eq!(history_reads(&gateway, &id, SESSION_7), vec!["limit=500"]);
    assert_eq!(
        boat.state(&boat_id).as_deref(),
        Some("archived"),
        "reading never wakes it"
    );

    // Scrolling back reads the page before from Gateway, down to the first event.
    let _ = laptop.transcript(&id, SESSION_7, true);
    until(
        "the older page",
        || matches!(laptop.transcript(&id, SESSION_7, false), Some(Ok(read)) if read.start == Some(1)),
    )
    .await;
    let Some(Ok(all)) = laptop.transcript(&id, SESSION_7, false) else {
        panic!("the session reads");
    };
    assert!(!all.more);
    assert_eq!(all.blocks.len(), 650);
    assert_eq!(history_reads(&gateway, &id, SESSION_7)[1], "before=151&limit=500");

    // Awake again: the machine adds what Gateway did not have yet, and nothing shows twice.
    laptop_cloud.wake(&id).expect("waking");
    until("connected", || matches!(only(&laptop).status, Status::Connected { .. })).await;
    until(
        "the machine's own events",
        || matches!(laptop.transcript(&id, SESSION_7, false), Some(Ok(read)) if read.last == 652),
    )
    .await;
    laptop_host.push_event(SESSION_7, said(653));
    until(
        "a pushed event",
        || matches!(laptop.transcript(&id, SESSION_7, false), Some(Ok(read)) if read.last == 653),
    )
    .await;
    let Some(Ok(awake)) = laptop.transcript(&id, SESSION_7, false) else {
        panic!("the session reads");
    };
    assert_eq!(awake.start, Some(1));
    assert_eq!(awake.blocks.len(), 653, "one block per event, none twice");
    assert!(
        !awake.blocks.contains(&Block::Omitted),
        "the machine's own copy of 640 replaced Gateway's placeholder"
    );
}

/// With cloud history off for the organization, or Gateway failing, a sleeping session reads as before (nothing until
/// its machine wakes); a failure says so, and Try again asks Gateway once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn history_off_keeps_todays_sleeping_session_and_a_failure_tries_again() {
    let dir = Scratch::new("history-off");
    let (_boat, gateway) = rig().await;
    let (desktop, desktop_env, desktop_cloud, _) = device(dir.path(), &gateway, DESKTOP);
    let (laptop, _laptop_env, laptop_cloud, _) = device(dir.path(), &gateway, LAPTOP);
    let desktop_settings = move || desktop_env.settings();
    project_start::start(&desktop, &desktop_cloud, &desktop_settings, &start(SESSION_8))
        .await
        .expect("started on the other device");
    let id = only(&desktop).id;
    asleep_on_the_laptop(&id, &desktop_cloud, &laptop, &laptop_cloud).await;
    let body = said(1).to_string();
    gateway.store_history(&id, SESSION_8, &[(1, 1, Some(body.as_str()))]);

    // Off: Gateway answers nothing, and the machine is asked as before: asleep, it has nothing to say.
    gateway.set_history_enabled(false);
    let _ = laptop.transcript(&id, SESSION_8, false);
    until("Gateway's answer", || {
        laptop.history(&id, SESSION_8) == Some(HistoryRead::Off)
    })
    .await;
    until("the machine's answer", || {
        laptop.transcript(&id, SESSION_8, false).is_some()
    })
    .await;
    assert_eq!(
        laptop
            .transcript(&id, SESSION_8, false)
            .and_then(Result::err)
            .as_deref(),
        Some(nexus_cloud::desktop::ASLEEP)
    );

    // Failing (a side chat on the same machine, `t_side`): the session says so; Try again reads it once Gateway is
    // back.
    gateway.set_history_enabled(true);
    gateway.store_history(&id, "t_side", &[(1, 1, Some(body.as_str()))]);
    gateway.refuse(Some((503, "overloaded")));
    let _ = laptop.transcript(&id, "t_side", false);
    until("the failure", || {
        matches!(laptop.history(&id, "t_side"), Some(HistoryRead::Failed(_)))
    })
    .await;
    gateway.refuse(None);
    laptop.read_history_again(&id, "t_side");
    assert_eq!(laptop.history(&id, "t_side"), None);
    let _ = laptop.transcript(&id, "t_side", false);
    until(
        "Gateway's page",
        || matches!(laptop.transcript(&id, "t_side", false), Some(Ok(read)) if read.last == 1),
    )
    .await;
    assert_eq!(laptop.history(&id, "t_side"), Some(HistoryRead::Kept));
}

/// A session with no project starts on an empty workspace: its start names no repository to clone.
#[test]
fn a_start_with_no_project_has_no_repository() {
    let mut with = start("t_r");
    assert_eq!(with.repo_url(), Some("https://github.com/acme/api"));
    with.repo = String::new();
    assert_eq!(with.repo_url(), None);
    with.repo = "  ".into();
    assert_eq!(with.repo_url(), None);
}

/// The read-only copy of this computer's notes reaches the session's machine. Gateway may start the agent first: its
/// `recall` reads the copy once it lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notes_copy_reaches_the_sessions_machine() {
    let dir = Scratch::new("memory");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    let copy: nexus_agent_memory::CloudNotes = serde_json::from_value(serde_json::json!({
        "notes": [{
            "id": "6f1c1a52-6d8e-4a8e-9c0a-2b7f5d1e3a10",
            "scope": "shared",
            "source": { "kind": "person" },
            "created_at": 1,
            "text": "Run the tests with just test",
        }],
        "leftOut": 0,
    }))
    .expect("a copy");
    let mut with = start(SESSION_1);
    with.memory = Some(copy.clone());
    let made = project_start::start(&machines, &cloud, &settings, &with).await;
    assert!(made.is_ok(), "{made:?}");
    let host = host.host.lock().expect("the host");
    assert_eq!(host.memory.len(), 1);
    assert_eq!(host.memory[0].0, serde_json::json!(copy));
}

/// A start with no copy (shared memory or the project's Memory off) sends an empty one, which keeps no note.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_with_no_copy_sends_an_empty_one() {
    let dir = Scratch::new("no-memory");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    let made = project_start::start(&machines, &cloud, &settings, &start(SESSION_2)).await;
    assert!(made.is_ok(), "{made:?}");
    let host = host.host.lock().expect("the host");
    assert_eq!(host.memory.len(), 1);
    assert_eq!(host.memory[0].0["notes"], serde_json::json!([]), "an empty copy");
}

/// A retry on the same machine with memory now off clears the copy the first attempt left there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retry_with_memory_off_clears_the_earlier_copy() {
    let dir = Scratch::new("memory-retry");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();

    let copy: nexus_agent_memory::CloudNotes = serde_json::from_value(serde_json::json!({
        "notes": [{
            "id": "6f1c1a52-6d8e-4a8e-9c0a-2b7f5d1e3a10",
            "scope": "shared",
            "source": { "kind": "person" },
            "created_at": 1,
            "text": "Run the tests with just test",
        }],
        "leftOut": 0,
    }))
    .expect("a copy");
    let mut first = start(SESSION_1);
    first.memory = Some(copy);
    let made = project_start::start(&machines, &cloud, &settings, &first).await;
    assert!(made.is_ok(), "{made:?}");

    // The same request on the same machine, with memory off now.
    let again = project_start::start(&machines, &cloud, &settings, &start(SESSION_1)).await;
    assert!(again.is_ok(), "{again:?}");
    let host = host.host.lock().expect("the host");
    assert_eq!(host.memory.len(), 2);
    assert_eq!(host.memory[0].0["notes"].as_array().map(Vec::len), Some(1));
    assert_eq!(host.memory[1].0["notes"], serde_json::json!([]), "the retry clears it");
}

/// A host that refuses the notes copy does not stop the start: the session goes on without notes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_notes_copy_does_not_stop_the_start() {
    let dir = Scratch::new("memory-refused");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    host.host.lock().expect("the host").refuse_memory = true;
    let made = project_start::start(&machines, &cloud, &settings, &start(SESSION_2)).await;
    assert!(made.is_ok(), "{made:?}");
    let host = host.host.lock().expect("the host");
    assert!(host.memory.is_empty(), "the host took no copy");
}

mod github_repos;
mod tool_calls;
