use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures::future::BoxFuture;
use nexus_workbench::{
    Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Workbench,
    acp_profile::{LocalProfile, LocalScope, Profile, ProfileId, Profiles},
    local_acp::{LocalEvent, SessionIdentity, StartLocal, UNAVAILABLE},
    process::{self, Spawn},
};
use serde_json::{Value, json};
use uuid::Uuid;

const MANIFEST: &str = env!("CARGO_MANIFEST_DIR");
const SCOPE: &str = "offline|personal";
const SCENARIO: &str = "ACP_SANDBOX_FIXTURE";
const TEST: &str = "agent_sandbox::local_acp::production_tests::production_acp_sandbox_lifecycle";

struct DesktopFixture(LocalScope);

impl Host for DesktopFixture {
    fn with_local_acp_owner(&self, visit: &mut dyn FnMut(&str, LocalScope, u64)) -> Result<(), String> {
        visit(SCOPE, self.0, 0);
        Ok(())
    }

    fn with_local_acp_publication(&self, publish: &mut dyn FnMut(&str, LocalScope, u64)) -> Result<(), String> {
        self.with_local_acp_owner(publish)
    }

    fn with_local_acp_effect(&self, effect: &mut dyn FnMut(&str, LocalScope, u64)) -> Result<(), String> {
        self.with_local_acp_owner(effect)
    }

    fn protect_local_acp(&self, spec: &Spawn) -> Result<Spawn, String> {
        let mut spec = spec.clone();
        // Use the temporary Desktop home instead of the test runner's OS account home.
        spec.env
            .insert("HOME".into(), std::env::var("HOME").expect("fixture home"));
        super::protect(&spec)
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
#[ignore = "requires bubblewrap and Linux user namespaces"]
fn production_acp_sandbox_lifecycle() {
    if let Ok(scenario) = std::env::var(SCENARIO) {
        tokio::runtime::Runtime::new()
            .expect("fixture runtime")
            .block_on(exercise(&scenario));
        return;
    }
    for scenario in ["drain", "unsupported", "startup-exit"] {
        run_isolated(TEST, scenario);
    }
}

#[test]
#[ignore = "requires bubblewrap and Linux user namespaces"]
fn local_acp_verifies_the_actual_directory_inside_bubblewrap() {
    if std::env::var(SCENARIO).as_deref() != Ok("grant-cwd") {
        run_isolated(
            "agent_sandbox::local_acp::production_tests::local_acp_verifies_the_actual_directory_inside_bubblewrap",
            "grant-cwd",
        );
        return;
    }

    use std::{fs, os::unix::fs::MetadataExt};

    let home = PathBuf::from(std::env::var_os("HOME").expect("fixture home"));
    let checkout = home.join("checkout");
    let other = home.join("other");
    fs::create_dir(&checkout).expect("create approved checkout");
    fs::create_dir(&other).expect("create another directory");
    let metadata = checkout.metadata().expect("read checkout identity");
    let spawn = Spawn {
        program: "/usr/bin/printenv".into(),
        args: vec!["ACP_FIXTURE".into()],
        cwd: checkout,
        env: [
            ("HOME".into(), home.to_str().expect("UTF-8 fixture home").into()),
            ("ACP_FIXTURE".into(), "literal value".into()),
        ]
        .into(),
    };
    let wrapped = super::protect_grant(
        &spawn,
        nexus_workbench::local_acp::CwdIdentity {
            device: metadata.dev(),
            inode: metadata.ino(),
        },
    )
    .expect("prepare the real local ACP launcher");
    assert!(wrapped.env.is_empty());
    assert_eq!(wrapped.args.iter().filter(|arg| *arg == "--unshare-pid").count(), 1);
    for (directory, expected_code) in [(&wrapped.cwd, 0), (&other, 126)] {
        let output = process::command(&wrapped.program)
            .args(&wrapped.args)
            .env_clear()
            .current_dir(directory)
            .output()
            .expect("launch isolated verifier");
        assert_eq!(
            output.status.code(),
            Some(expected_code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if expected_code == 0 {
            assert_eq!(output.stdout, b"literal value\n");
        } else {
            assert!(output.stdout.is_empty());
        }
    }
}

fn run_isolated(test: &str, scenario: &str) {
    let root = tempfile::tempdir().expect("fixture folder");
    let mut command = process::command(std::env::current_exe().expect("test executable"));
    command
        .args(["--ignored", "--exact", test])
        .env_clear()
        .env(SCENARIO, scenario)
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.path())
        .env("NEXUS_CONFIG", root.path().join("cli.json"));
    if scenario == "unsupported" {
        command.env("DBUS_SESSION_BUS_ADDRESS", "unix:abstract=acp-offline-fixture");
    }
    let output = command.output().expect("run with an isolated Desktop environment");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed;"),
        "{scenario}: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn exercise(scenario: &str) {
    let root = PathBuf::from(std::env::var_os("HOME").expect("fixture home"));
    let vault = root.join(".nexus/vault.json");
    let cli = root.join("cli.json");
    let public = root.join("project.txt");
    let trace = root.join("trace.jsonl");
    std::fs::create_dir(root.join(".nexus")).expect("fixture Desktop folder");
    std::fs::write(&vault, "synthetic Desktop credential").expect("seed fixture vault");
    std::fs::write(&cli, "synthetic CLI credential").expect("seed fixture CLI config");
    std::fs::write(&public, "project fixture").expect("seed readable project");
    let mut env: BTreeMap<String, String> = [
        ("ACP_PRIVATE_FILE", &vault),
        ("ACP_EMPTY_FILE", &cli),
        ("ACP_PUBLIC_FILE", &public),
        ("ACP_TRACE", &trace),
    ]
    .into_iter()
    .map(|(key, path)| (key.into(), path.to_str().expect("UTF-8 fixture path").into()))
    .collect();
    if scenario == "startup-exit" {
        env.insert("ACP_REFUSE_OPEN".into(), "1".into());
    }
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
    let wb = Workbench::new(
        nexus_workbench::app_store::open(&root, true).expect("open fixture history"),
        Arc::new(DesktopFixture(owner)),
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
    let started = wb.start_local_acp(
        StartLocal::Fresh {
            selection,
            project_id: "offline",
            title: "Sandbox fixture",
        },
        &mut profiles,
        &root,
    );
    if scenario == "unsupported" {
        assert_eq!(started.err().expect("unsupported sandbox must refuse"), UNAVAILABLE);
        assert!(!trace.exists());
        return;
    }
    let mut peer = started.expect("start the real local launcher");
    if scenario == "startup-exit" {
        let error = tokio::time::timeout(Duration::from_secs(5), peer.wait())
            .await
            .expect("startup failure deadline")
            .expect_err("the fixture exits during initialize");
        assert!(error.contains("before opening a session"), "{error}");
        assert!(!error.contains("synthetic private stderr"));
        return;
    }
    receive(&mut peer, |event| matches!(event, LocalEvent::Ready { .. })).await;
    peer.prompt("descendant".into()).expect("start the descendant fixture");
    receive(&mut peer, |event| matches!(event, LocalEvent::Delta { .. })).await;
    let child = read_trace(&trace)
        .into_iter()
        .find(|row| row["descendant"].is_number())
        .expect("traced child");
    let pid = host_pid(
        child["descendant"].as_u64().expect("namespace PID"),
        child["namespace"].as_str().expect("PID namespace"),
    );
    peer.interrupt().expect("interrupt the stuck fixture");
    tokio::time::timeout(Duration::from_secs(5), peer.wait())
        .await
        .expect("exit deadline")
        .expect_err("peer ignores cancellation and needs termination");
    tokio::time::timeout(Duration::from_secs(5), async {
        while pid.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the descendant PID must disappear");
    assert!(!read_trace(&trace).iter().any(|row| row["orphaned"] == true));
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

fn host_pid(ns_pid: u64, namespace: &str) -> PathBuf {
    std::fs::read_dir("/proc")
        .expect("scan for the fixture child")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            std::fs::read_link(path.join("ns/pid")).is_ok_and(|link| link == Path::new(namespace))
                && std::fs::read_to_string(path.join("status")).is_ok_and(|status| {
                    status
                        .lines()
                        .filter_map(|line| line.strip_prefix("NSpid:"))
                        .any(|pids| {
                            pids.split_ascii_whitespace().last().and_then(|pid| pid.parse().ok()) == Some(ns_pid)
                        })
                })
        })
        .expect("find the descendant's host PID before interrupt")
}
