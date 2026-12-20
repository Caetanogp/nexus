use tokio::io::{AsyncReadExt, duplex};
use tokio::sync::oneshot;

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_allow_yields_to_the_buffered_tool_withdrawal() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("buffered-withdrawal".into())
        .expect("queue fixture prompt");
    let request = ask(&mut process).await;

    let (entered, blocked) = oneshot::channel();
    let (unblock, release) = std_mpsc::channel();
    *fixture.host.2.lock().expect("install publication gate") = Some(OwnerGate {
        skip: 0,
        entered,
        release,
    });
    std::fs::write(fixture.dir.path().join("release-output"), "").expect("release withdrawal batch");
    timeout(Duration::from_secs(5), blocked)
        .await
        .expect("reach the first frame in the batch")
        .expect("signal the blocked publication");
    process
        .decide(request.clone(), true)
        .expect("queue Allow before reading the withdrawal");
    unblock.send(()).expect("resume output processing");

    turn(&mut process, TurnStatus::Completed).await;
    process.stop().await.expect("stop the fixture");
    assert_eq!(
        saved_approval_outcomes(&wb, process.id(), &request),
        [Decision::Expired]
    );
    assert_eq!(
        fixture
            .trace()
            .iter()
            .filter_map(|row| row["decision"].as_str())
            .collect::<Vec<_>>(),
        ["cancel"]
    );
}

#[tokio::test(start_paused = true)]
async fn cancellation_replies_share_one_write_budget() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let history = wb.custom_acp_history();
    let mut profiles = fixture.registry();
    let selected = history
        .select(SessionIdentity::Acp(fixture.id), &mut profiles)
        .expect("select fixture");
    let start = history.prepare(selected, &mut profiles).expect("prepare fixture");
    let run = history
        .record_start(&start, "fixture", "Offline")
        .expect("claim fixture");
    let (output, _) = broadcast::channel(1);
    let approvals = Approvals::default();
    let mut session = Session {
        driver: local_driver(&start, fixture.dir.path()).expect("create the local driver"),
        turns: Turns::new(&wb, &run, &output, &approvals),
    };

    let (mut writer, mut reader) = duplex(2);
    let replies = ["a", "b", "c"].map(|reply| Out::Reply(reply.into()));
    let (result, mut reader) = tokio::join!(session.apply(Vec::from(replies), &mut writer), async {
        let mut received = [0; 2];
        for expected in [b"a\n", b"b\n"] {
            tokio::time::sleep(WRITE * 3 / 4).await;
            reader.read_exact(&mut received).await.expect("read one reply");
            assert_eq!(&received, expected);
        }
        reader
    });
    assert!(
        matches!(result, Err(AccessError::Operation(message)) if message == "The local ACP agent stopped reading input.")
    );
    drop(writer);
    let mut remaining = Vec::new();
    reader
        .read_to_end(&mut remaining)
        .await
        .expect("read remaining replies");
    assert!(remaining.is_empty());
    history.fail_start(&run).expect("release fixture claim");
}

#[tokio::test]
async fn force_stop_kills_the_running_peer_and_its_descendant() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    ready(&mut process).await;
    process
        .prompt("descendant".into())
        .expect("start the peer's descendant");
    event(&mut process, |event| matches!(event, LocalEvent::Delta { .. })).await;
    let trace = fixture.trace();
    let pids = ["pid", "descendant"].map(|key| {
        let pid = trace
            .iter()
            .find_map(|row| row[key].as_u64())
            .expect("traced process ID");
        PathBuf::from("/proc").join(pid.to_string())
    });
    assert!(pids.iter().all(|pid| pid.exists()));

    wb.force_stop_local_acp();
    timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("reap the force-stopped peer")
        .expect_err("force stop interrupted the live peer");
    timeout(Duration::from_secs(5), async {
        while pids.iter().any(|pid| pid.exists()) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("both process IDs disappear");
    assert!(!fixture.trace().iter().any(|row| row["orphaned"] == true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn force_stop_kills_a_peer_that_registers_after_the_deadline() {
    let fixture = Arc::new(Fixture::new());
    fixture.approve(false);
    let wb = fixture.workbench();
    let (entered, release) = fixture.pause_owner_check(1);
    let launch = {
        let fixture = fixture.clone();
        let wb = wb.clone();
        nexus_task::spawn(async move { fixture.try_fresh(&wb).await })
    };
    timeout(Duration::from_secs(5), entered)
        .await
        .expect("reach the launch gate")
        .expect("signal launch admission");

    wb.force_stop_local_acp();
    release.send(()).expect("let the peer finish launching");
    let process = timeout(Duration::from_secs(5), launch)
        .await
        .expect("finish the late launch")
        .expect("launch task completes")
        .expect("register the late peer");
    // The late peer can be killed before Python writes its startup trace.
    let pid = fixture
        .trace()
        .iter()
        .find_map(|row| row["pid"].as_u64())
        .unwrap_or_else(|| u64::from(process.control.spawned_pid));
    let pid = PathBuf::from("/proc").join(pid.to_string());
    timeout(Duration::from_secs(5), process.wait())
        .await
        .expect("reap the late peer")
        .expect_err("the late peer is killed");
    timeout(Duration::from_secs(5), async {
        while pid.exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the late peer's process ID disappears");
}
