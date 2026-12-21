use super::*;
use crate::run_mark::{self, RUN_VAR};

async fn start_descendant(fixture: &Fixture, process: &mut LocalProcess, script: &str) -> (u32, String) {
    ready(process).await;
    process.prompt(script.into()).expect("start the detached fixture");
    turn(process, TurnStatus::Completed).await;

    let trace = fixture.trace();
    let child = trace
        .iter()
        .find(|row| row["detached_pid"].is_u64())
        .expect("the peer recorded the detached child");
    let pid = u32::try_from(child["detached_pid"].as_u64().expect("child PID")).expect("PID fits in u32");
    let mark = child["run_mark"].as_str().expect("the peer received a run mark");
    assert_eq!(run_mark::owner(mark).map(|(pid, _)| pid), Some(std::process::id()));
    assert!(nexus_process_tree::has_env(pid, RUN_VAR, mark));
    (pid, mark.into())
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_ends_a_marked_descendant_in_a_separate_session() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    let (pid, mark) = start_descendant(&fixture, &mut process, "detached-descendant").await;

    let started = Instant::now();
    wb.drain_local_acp().await;
    assert!(started.elapsed() >= run_mark::LEFTOVER_GRACE);
    process.wait().await.expect("stop the custom peer");
    timeout(Duration::from_secs(3), async {
        while nexus_process_tree::has_env(pid, RUN_VAR, &mark) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the detached process must end with the run");
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_force_stop_ends_detached_descendants_before_the_actor_can_clean_up() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    let (pid, mark) = start_descendant(&fixture, &mut process, "detached-descendant").await;

    wb.force_stop_local_acp();
    // Keep the current-thread actor from reaping the peer while this check runs.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while nexus_process_tree::has_env(pid, RUN_VAR, &mark) {
        assert!(
            std::time::Instant::now() < deadline,
            "forced stop left the detached child alive"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    process.wait().await.expect_err("forced shutdown killed the peer");
}

#[runtime_test(flavor = "current_thread")]
pub async fn runtime_reaps_detached_descendants_that_hold_stdout_open_on_peer_exit() {
    let fixture = Fixture::new();
    fixture.approve(false);
    let wb = fixture.workbench();
    let mut process = fixture.fresh(&wb).await;
    let (pid, mark) = start_descendant(&fixture, &mut process, "exit-with-detached-output").await;

    std::fs::write(fixture.dir.path().join("release-exit"), "").expect("let the peer exit");
    timeout(process::DRAIN + Duration::from_secs(3), process.wait())
        .await
        .expect("finish after the detached child closes stdout")
        .expect("the peer exited cleanly");
    assert!(!nexus_process_tree::has_env(pid, RUN_VAR, &mark));
}
