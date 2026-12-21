use std::{
    collections::BTreeMap,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::future::BoxFuture;
use nexus_workbench::{
    Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Workbench,
    acp_profile::{LocalProfile, LocalScope, Profile, ProfileId, Profiles},
    event::{SessionAgent, ThreadStatus},
    local_acp::{LocalEvent, SessionIdentity, StartLocal, UNAVAILABLE},
    process::{self, Spawn},
    store::custom::CustomThreadStatus,
};
use serde_json::{Value, json};
use uuid::Uuid;

const MANIFEST: &str = env!("CARGO_MANIFEST_DIR");
const SCOPE: &str = "offline|personal";
const SCENARIO: &str = "ACP_SANDBOX_FIXTURE";
const TEST: &str = "agent_sandbox::local_acp_tests::custom_launch_uses_the_shared_wrapper";

struct DesktopFixture {
    owner: LocalScope,
    install_policy_on_claim: Mutex<Option<PathBuf>>,
}

impl Host for DesktopFixture {
    fn with_local_acp_owner(&self, visit: &mut dyn FnMut(&str, LocalScope)) -> Result<(), String> {
        if let Some(path) = self.install_policy_on_claim.lock().expect("policy fixture lock").take() {
            std::fs::write(path, r#"{"org":"managed-fixture"}"#).expect("install policy after preflight");
        }
        visit(SCOPE, self.owner);
        Ok(())
    }

    fn with_local_acp_publication(&self, publish: &mut dyn FnMut(&str, LocalScope)) -> Result<(), String> {
        self.with_local_acp_owner(publish)
    }

    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
        panic!("fixture must use the local-only launcher")
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        panic!("fixture must not use Gateway")
    }

    fn price(&self, _: &str, _: &nexus_workbench::event::Usage) -> Option<f64> {
        panic!("fixture must not use pricing")
    }

    fn emit(&self, _: Emit) {
        panic!("fixture must not use shared session events")
    }
}

#[test]
fn custom_launch_uses_the_shared_wrapper() {
    if let Ok(scenario) = std::env::var(SCENARIO) {
        let home = create_fixture_home();
        match scenario.as_str() {
            "wrapped" => nexus_workbench::agent_sandbox::install(wrap_fixture),
            // Use the fixture's own managed file so the test can install it without touching system policy.
            "managed" => {
                nexus_workbench::local_acp::install_launch_setup(fixture_policy, crate::local_acp::prepare_cli_config)
            }
            _ => panic!("unknown ACP fixture scenario"),
        }
        assert_eq!(super::serve(), None, "install the Desktop launch hook");
        tokio::runtime::Runtime::new()
            .expect("fixture runtime")
            .block_on(exercise(&scenario, home));
        return;
    }
    run_isolated("wrapped");
}

#[test]
fn managed_policy_written_after_preflight_stops_an_approved_launch() {
    run_isolated("managed");
}

fn fixture_policy() -> Result<(), String> {
    let file = PathBuf::from(std::env::var_os("HOME").expect("fixture home")).join("managed.json");
    let policy = nexus_desktop_core::policy::Policy {
        managed: nexus_client::config::load_managed_config(&file),
        ..Default::default()
    };
    crate::local_acp::allows_unmanaged_launch(&policy, &file, &file)
        .then_some(())
        .ok_or_else(|| UNAVAILABLE.into())
}

fn run_isolated(scenario: &str) {
    let parent = tempfile::tempdir().expect("private fixture parent");
    let home = parent.path().join("home");
    let output = fixture_child(scenario, &home)
        .output()
        .expect("run with an isolated Desktop environment");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("1 passed;"),
        "{scenario}: {stdout}\n{stderr}"
    );
}

fn fixture_child(scenario: &str, home: &Path) -> std::process::Command {
    let mut command = process::command(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", TEST, "--nocapture"])
        .env_clear()
        .env(SCENARIO, scenario)
        .env("NEXUS_DESKTOP_LOCAL_ACP", "1")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("NEXUS_CONFIG", home.join("cli.json"))
        .env("NEXUS_API_KEY", "synthetic-parent-key")
        .env(nexus_desktop_core::agent_cli_config::FLAG, "1");
    command
}

fn create_fixture_home() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").expect("fixture home"));
    let config = std::env::var_os("NEXUS_CONFIG").expect("fixture CLI config");
    assert_eq!(
        Path::new(&config),
        home.join("cli.json"),
        "fixture config belongs in fixture home"
    );
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .expect("create fresh fixture home");
    home
}

async fn exercise(scenario: &str, root: PathBuf) {
    let trace = root.join("trace.jsonl");
    let expected_config = crate::paths::agent_cli_config_dir()
        .expect("fixture CLI config directory")
        .join(nexus_desktop_core::agent_cli_config::FILE);
    let env: BTreeMap<String, String> = [("ACP_EXPECTED_CONFIG", &expected_config), ("ACP_TRACE", &trace)]
        .into_iter()
        .map(|(key, path)| (key.into(), path.to_str().expect("UTF-8 fixture path").into()))
        .collect();
    let program = Path::new(MANIFEST)
        .join("../nexus-workbench/tests/fixtures/acp/fresh")
        .canonicalize()
        .expect("locate offline peer");
    let owner = LocalScope {
        user: Uuid::new_v4(),
        installation: Uuid::new_v4(),
    };
    let mut profiles = Profiles::open(&root.join("approvals.db"), SCOPE, owner, |_, _| BTreeMap::new())
        .expect("open fixture registry");
    let id = ProfileId::generate();
    let profile = Profile::parse(
        &json!({
            "version": 1, "name": "Offline peer", "protocol": "acp",
            "command": program, "env": env.keys().collect::<Vec<_>>(),
        })
        .to_string(),
    )
    .expect("parse fixture profile");
    profiles
        .insert(id, owner, LocalProfile::new(profile, env).expect("fixture environment"))
        .expect("save profile");
    let review = profiles.review(id, owner).expect("review profile");
    profiles.approve(id, owner, review).expect("approve profile");
    let host = Arc::new(DesktopFixture {
        owner,
        install_policy_on_claim: Mutex::new(None),
    });
    let wb = Workbench::new(
        nexus_workbench::app_store::open(&root, true).expect("open fixture history"),
        host.clone(),
        Config {
            scope: SCOPE.into(),
            interrupt_grace: Duration::from_millis(100),
            ..Config::default()
        },
    )
    .expect("start fixture workbench");
    let history = wb.custom_acp_history();
    let selection = history
        .select(SessionIdentity::Acp(id), &mut profiles)
        .expect("select approval");
    if scenario == "managed" {
        // The next owner check starts the history claim, after the initial launch policy check passed.
        *host.install_policy_on_claim.lock().expect("policy fixture lock") = Some(root.join("managed.json"));
    }
    let started = wb
        .start_local_acp(
            StartLocal::Fresh {
                selection,
                project_id: "offline",
                title: "Sandbox fixture",
            },
            &mut profiles,
            &root,
        )
        .await;
    if scenario == "managed" {
        assert_eq!(started.err().as_deref(), Some(UNAVAILABLE));
        let threads = history.threads().expect("fixture history");
        assert_eq!(threads.len(), 1, "the policy changed after the initial launch check");
        assert_eq!(threads[0].status, CustomThreadStatus::Known(ThreadStatus::Interrupted));
        assert!(!trace.exists(), "managed policy must block the peer before it starts");
        return;
    }
    let mut peer = started.expect("start the real local launcher");
    receive(&mut peer, |event| matches!(event, LocalEvent::Ready { .. })).await;
    let started = read_trace(&wrapped_trace(&root, peer.id()));
    assert_eq!(started[0]["env"]["NEXUS_API_KEY"], false);
    assert!(!trace.exists(), "the peer received the shared wrapper's command");
    tokio::time::timeout(Duration::from_secs(5), peer.stop())
        .await
        .expect("fixture shutdown deadline")
        .expect("stop the fixture");
}

fn wrap_fixture(spawn: &Spawn, agent: SessionAgent, thread: &str) -> std::io::Result<Option<Spawn>> {
    assert_eq!(agent, SessionAgent::Acp);
    let mut spawn = spawn.clone();
    let trace = wrapped_trace(&spawn.cwd, thread);
    spawn
        .env
        .insert("ACP_TRACE".into(), trace.to_str().expect("UTF-8 fixture path").into());
    Ok(Some(spawn))
}

fn wrapped_trace(root: &Path, thread: &str) -> PathBuf {
    root.join(format!("wrapped-{thread}.jsonl"))
}

async fn receive(peer: &mut nexus_workbench::local_acp::LocalProcess, matches: impl Fn(&LocalEvent) -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = peer.events().recv().await.expect("peer must reach the expected event");
            if matches(&event) {
                break;
            }
        }
    })
    .await
    .expect("event deadline");
}

fn read_trace(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .expect("read fixture trace")
        .lines()
        .map(|line| serde_json::from_str(line).expect("decode fixture trace"))
        .collect()
}
