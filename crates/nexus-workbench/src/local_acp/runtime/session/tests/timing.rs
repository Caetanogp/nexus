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
