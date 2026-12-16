//! Typing in a cloud session wakes its machine only when Gateway says it sleeps (#1529). A machine that runs never
//! reads as starting, even when this device's saved state still says it sleeps.

use super::*;

/// The `POST …/wake` calls Gateway answered.
fn wakes(gateway: &FakeGateway) -> usize {
    gateway
        .calls()
        .iter()
        .filter(|call| call.method == "POST" && call.path.ends_with("/wake"))
        .count()
}

/// The lines device `env` showed above the composer since `from`, skipping none.
fn lines_since(env: &TestEnv, from: usize) -> Vec<StartLine> {
    let lines = env.lines.lock().expect("the lines");
    lines[from..].iter().flatten().cloned().collect()
}

fn lines_seen(env: &TestEnv) -> usize {
    env.lines.lock().expect("the lines").len()
}

/// The laptop saved the machine asleep, then the desktop woke it: typing on the laptop asks Gateway, which says it
/// runs. No wake is sent, the relay connects again, and no line shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn typing_on_a_running_machine_saved_asleep_neither_wakes_nor_shows_a_start() {
    let dir = Scratch::new("typing-running");
    let (_boat, gateway) = rig().await;
    let (desktop, desktop_env, desktop_cloud, _) = device(dir.path(), &gateway, DESKTOP);
    let (laptop, laptop_env, laptop_cloud, _) = device(dir.path(), &gateway, LAPTOP);
    let desktop_settings = move || desktop_env.settings();
    let thread = project_start::start(&desktop, &desktop_cloud, &desktop_settings, &start(SESSION_3))
        .await
        .expect("started on the desktop");
    let id = only(&desktop).id;
    asleep_on_the_laptop(&id, &desktop_cloud, &laptop, &laptop_cloud).await;

    // The desktop's message wakes it; the laptop has not listed it since.
    let sent = desktop
        .call(
            &id,
            "wb_send",
            serde_json::json!({ "threadId": &thread, "text": "Go on" }),
        )
        .await;
    assert!(matches!(sent, Ok(Ok(_))), "{sent:?}");
    assert_eq!(only(&laptop).info.state, CloudState::Sleeping, "stale on the laptop");
    let (asked, from) = (wakes(&gateway), lines_seen(&laptop_env));

    let woke = laptop_cloud.wake_if_asleep(&id).await;
    assert_eq!(woke, Ok(false), "Gateway says it runs");
    until("connected", || matches!(only(&laptop).status, Status::Connected { .. })).await;
    assert_eq!(wakes(&gateway), asked, "no wake for a running machine");
    assert_eq!(only(&laptop).info.state, CloudState::Ready);
    assert_eq!(lines_since(&laptop_env, from), Vec::<StartLine>::new(), "a reconnect shows no line");
}

/// A machine that really sleeps: typing wakes it once, and its line says it wakes, never that it starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn typing_on_a_sleeping_machine_wakes_it_once() {
    let dir = Scratch::new("typing-asleep");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _host) = device(dir.path(), &gateway, LAPTOP);
    let settings = {
        let env = env.clone();
        move || env.settings()
    };
    project_start::start(&machines, &cloud, &settings, &start(SESSION_6))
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
    assert_eq!(only(&machines).info.state, CloudState::Sleeping);
    let (asked, from) = (wakes(&gateway), lines_seen(&env));

    assert_eq!(cloud.wake_if_asleep(&id).await, Ok(true));
    until("connected", || matches!(only(&machines).status, Status::Connected { .. })).await;
    assert_eq!(wakes(&gateway), asked + 1, "one wake");
    let lines = lines_since(&env, from);
    assert!(
        lines
            .iter()
            .any(|line| matches!(line, StartLine::Busy(text) if text.starts_with("Waking the machine"))),
        "{lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| matches!(line, StartLine::Busy(text) if text.starts_with("Starting a machine"))),
        "{lines:?}"
    );
    assert_eq!(
        words::machine_line(&only(&machines), now()),
        None,
        "nothing once it runs"
    );
}
