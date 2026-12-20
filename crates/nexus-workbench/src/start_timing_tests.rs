use super::*;

const MS: Duration = Duration::from_millis(1);

#[test]
fn the_line_names_the_session_and_each_step_that_took_time() {
    let steps = [
        ("mentions", 210 * MS),
        ("files", Duration::from_micros(300)),
        ("worktree", 2100 * MS),
        ("spawn", 5 * MS),
    ];
    assert_eq!(
        line(Some("t_ab12"), false, 2315 * MS, &steps),
        "session t_ab12 started in 2.31 s: mentions 210 ms, worktree 2.10 s, spawn 5 ms"
    );
}

#[test]
fn a_failed_start_before_its_id_says_so() {
    assert_eq!(
        line(None, true, 40 * MS, &[("files", Duration::ZERO)]),
        "new session failed to start after 40 ms"
    );
}

#[tokio::test]
async fn marks_count_only_inside_a_timed_start() {
    mark("outside");
    let timing = Timing::new();
    timing
        .clone()
        .scope(async {
            name("t_x");
            mark("worktree");
            let carried = current().expect("the start under way");
            nexus_task::spawn(carried.scope(async { mark("setup") }))
                .await
                .expect("the spawned part ran");
        })
        .await;
    let steps = timing.steps();
    assert_eq!(steps.id.as_deref(), Some("t_x"));
    let names: Vec<_> = steps.steps.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["worktree", "setup"]);
}
