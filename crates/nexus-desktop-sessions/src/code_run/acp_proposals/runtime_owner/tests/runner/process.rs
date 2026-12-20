use std::{os::unix::fs::PermissionsExt as _, path::PathBuf};

use nexus_workbench::local_acp::{LocalEvent, LocalProcess, StartLocal};

use super::*;

struct Peer {
    process: LocalProcess,
    pid: PathBuf,
    trace: PathBuf,
}

impl Peer {
    async fn start_descendant(&mut self) -> PathBuf {
        self.process
            .prompt("descendant".into())
            .expect("start the peer's descendant");
        timeout(LIMIT, async {
            while !matches!(
                self.process
                    .events()
                    .recv()
                    .await
                    .expect("receive the descendant turn's output"),
                LocalEvent::Delta { .. }
            ) {}
        })
        .await
        .expect("the descendant turn starts");

        let trace = std::fs::read_to_string(&self.trace).expect("read the descendant trace");
        let pid = trace
            .lines()
            .find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line).expect("read a peer trace record")["descendant"]
                    .as_u64()
            })
            .expect("traced descendant PID");
        let path = PathBuf::from("/proc").join(pid.to_string());
        assert!(path.exists(), "the descendant must be running before shutdown");
        path
    }

    async fn stopped(&self, deadline: Duration) {
        timeout(deadline, self.process.wait())
            .await
            .expect("the peer stops before the deadline")
            .expect("finish the peer's cleanup");
        assert!(!self.pid.exists(), "the peer was not reaped");
    }
}

impl RunnerFixture {
    async fn launch_peer(&self, ignore_term: bool) -> Peer {
        nexus_workbench::local_acp::install_launch_setup(|| Ok(()), || None);
        let fixture_peer = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexus-workbench/tests/fixtures/acp/fresh")
            .canonicalize()
            .expect("find the offline peer");
        let (command, args) = if ignore_term {
            let wrapper = self.dir.path().join("ignore-term");
            std::fs::write(&wrapper, "#!/bin/sh\ntrap '' TERM\nexec \"$@\"\n").expect("write the peer wrapper");
            std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700))
                .expect("allow the wrapper to run");
            (wrapper, vec![fixture_peer])
        } else {
            (fixture_peer, Vec::new())
        };
        let trace = self.dir.path().join(format!("{}.jsonl", Uuid::new_v4()));
        let values = BTreeMap::from([
            ("ACP_TRACE".into(), trace.to_str().expect("UTF-8 trace path").into()),
            ("ACP_UNIQUE_NATIVE".into(), "1".into()),
        ]);
        let profile = Profile::parse(
            &serde_json::json!({
                "version": 1, "protocol": "acp", "name": "Offline peer", "command": command, "args": args,
                "env": values.keys().collect::<Vec<_>>(),
            })
            .to_string(),
        )
        .expect("parse the offline peer profile");

        let adapter = self.adapter();
        let admitted = adapter
            .admission(adapter.checked_installation().expect("read installation"))
            .expect("read the admitted owner");
        let path = local_acp::profile_database().expect("resolve the validated registry");
        let mut profiles = Profiles::open(&path, &admitted.scope, admitted.owner, |_, _| values.clone())
            .expect("open the owner's profiles");
        let id = ProfileId::generate();
        profiles
            .insert(
                id,
                admitted.owner,
                LocalProfile::new(profile, values).expect("set the trace value"),
            )
            .expect("save the offline profile");
        let review = profiles.review(id, admitted.owner).expect("review the offline profile");
        profiles
            .approve(id, admitted.owner, review)
            .expect("approve the offline profile");

        let wb = self.runner.api.workbench();
        let selection = wb
            .custom_acp_history()
            .select(SessionIdentity::Acp(id), &mut profiles)
            .expect("select the approved profile through the Desktop owner");
        let mut process = wb
            .start_local_acp(
                StartLocal::Fresh {
                    selection,
                    project_id: "fixture",
                    title: "Offline peer",
                },
                &mut profiles,
                self.dir.path(),
            )
            .await
            .expect("launch the approved peer through the Desktop owner");
        timeout(LIMIT, async {
            while !matches!(
                process.events().recv().await.expect("receive peer event"),
                LocalEvent::Ready { .. }
            ) {}
        })
        .await
        .expect("peer becomes ready");

        let contents = std::fs::read_to_string(&trace).expect("read the peer trace");
        let first: serde_json::Value = serde_json::from_str(contents.lines().next().expect("first peer trace record"))
            .expect("parse the peer's startup record");
        let pid = PathBuf::from("/proc").join(first["pid"].as_u64().expect("peer PID").to_string());
        assert!(pid.exists(), "the peer must be running before withdrawal");
        Peer { process, pid, trace }
    }
}

async fn assert_withdrawal_stops_peer(withdraw: impl FnOnce(&CodeRunner)) {
    let fixture = RunnerFixture::new();
    fixture.bind().await;
    let peer = fixture.launch_peer(false).await;

    withdraw(&fixture.runner);
    fixture.assert_unbound();
    peer.stopped(LIMIT).await;
}

#[tokio::test]
async fn withdrawing_the_account_stops_the_peer() {
    assert_withdrawal_stops_peer(CodeRunner::clear_acp_proposal_account).await;
}

#[tokio::test]
async fn signing_out_stops_the_peer() {
    assert_withdrawal_stops_peer(CodeRunner::signed_out).await;
}

#[tokio::test]
async fn changing_scope_stops_the_peer() {
    assert_withdrawal_stops_peer(|runner| runner.set_scope(RENAMED)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutting_down_drains_the_peer() {
    let fixture = RunnerFixture::new();
    fixture.bind().await;
    let mut peer = fixture.launch_peer(false).await;
    let descendant = peer.start_descendant().await;

    tokio::task::block_in_place(|| fixture.runner.shutdown());
    assert!(!peer.pid.exists(), "shutdown returned before reaping the peer");
    fixture.assert_unbound();
    peer.stopped(LIMIT).await;
    timeout(LIMIT, async {
        while descendant.exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("shutdown stops the descendant with its peer");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_update_deadline_kills_the_peer_and_cancelling_reopens_admission() {
    let fixture = RunnerFixture::new();
    fixture.bind().await;
    let peer = fixture.launch_peer(true).await;
    let held_drain = fixture.adapter().runtime_owner.drain.lock().await;
    tokio::task::block_in_place(|| fixture.runner.shutdown_runner(true, Duration::ZERO));
    fixture.assert_unbound();
    drop(held_drain);

    // This peer ignores TERM and would otherwise need the whole TERM grace period.
    peer.stopped(nexus_workbench::process::TERM_GRACE / 2).await;
    fixture.runner.cancel_update_restart();
    fixture.bind().await;
    let reopened = fixture.launch_peer(false).await;
    reopened
        .process
        .stop()
        .await
        .expect("stop the peer admitted after cancellation");
}
