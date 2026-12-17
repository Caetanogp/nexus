//! An error that heals (a 502, a sandbox still starting, a dropped hello) is waited out, not shown as a failure; and a
//! wake that never connects stops counting.

use std::sync::Arc;

use super::reconnect_tests::{NoSink, running};
use super::*;

/// A start that has said its steps up to `step`, as a create or a wake does.
fn coming_up(inner: &Inner, id: &str, step: CloudStep) {
    inner.progress(id, step, Some("Starting the machine"), None);
}

/// A running machine whose relay stands still: its own connects in the background (which fail here, with no host)
/// do not race the steps a test says.
async fn still() -> super::reconnect_tests::Rig {
    let rig = running().await;
    let live = rig.cloud.inner.live_get(&rig.id).expect("live");
    let remote = live.remote().expect("its relay");
    remote.hold();
    remote.wait_for_link().await;
    live.set_failed(None);
    rig
}

fn last(inner: &Inner, id: &str) -> CloudProgress {
    inner
        .live_get(id)
        .and_then(|live| live.progress.lock().ok()?.clone())
        .expect("a step")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gateway_error_that_heals_is_waited_out_not_failed() {
    let rig = still().await;
    let inner = &rig.cloud.inner;
    let owner = inner.owner().expect("signed in");
    coming_up(inner, &rig.id, CloudStep::Start);
    let bad_gateway = CloudError::Api {
        status: 502,
        code: "sandbox_direct_failed".into(),
        message: String::new(),
    };
    let stopped = inner.stop(owner, &rig.id, CloudStep::Start, bad_gateway);
    assert!(stopped.heals);
    let live = inner.live_get(&rig.id).expect("live");
    // A call waiting on the machine goes on waiting: nothing failed.
    assert_eq!(live.failed(), None);
    let step = last(inner, &rig.id);
    assert_eq!((step.error, step.detail.as_deref()), (None, Some(RECONNECTING)));

    // Only a person can fix this one: it fails, with Try again.
    let refused = CloudError::OverBudget;
    let stopped = inner.stop(owner, &rig.id, CloudStep::Start, refused);
    assert!(!stopped.heals);
    assert!(live.failed().is_some());
    let _ = std::fs::remove_dir_all(&rig.env.data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_hello_fails_only_once_the_link_gives_up() {
    let rig = still().await;
    let inner = &rig.cloud.inner;
    let owner = inner.owner().expect("signed in");
    coming_up(inner, &rig.id, CloudStep::Connect);
    let sink = CloudSink {
        inner: Arc::downgrade(inner),
        id: rig.id.clone(),
        owner,
        app: Arc::new(NoSink),
    };
    let lost = |retry_in_secs| Status::Unreachable {
        error: "HTTP 502".into(),
        retry_in_secs,
    };
    sink.status(&lost(4));
    let live = inner.live_get(&rig.id).expect("live");
    assert_eq!(live.failed(), None, "a link that tries again failed the start");
    assert_eq!(last(inner, &rig.id).detail.as_deref(), Some(RECONNECTING));
    sink.status(&lost(0));
    assert!(live.failed().is_some(), "a link that gave up did not fail the start");
    let _ = std::fs::remove_dir_all(&rig.env.data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_that_never_connects_stops_counting() {
    let rig = still().await;
    let inner = &rig.cloud.inner;
    let owner = inner.owner().expect("signed in");
    let live = inner.live_get(&rig.id).expect("live");
    live.ask_wake();
    assert!(live.waking());
    // The wake was asked for longer ago than any wake takes, and it never connected.
    let long_ago = Instant::now()
        .checked_sub(WAKE_DEADLINE + Duration::from_secs(1))
        .expect("an earlier instant");
    *live.wake_at.lock().expect("wake_at") = Some(long_ago);
    *live.woke.lock().expect("woke") = Some(long_ago);
    assert!(!live.waking());
    // Gateway put it to sleep when idle: that holds now, instead of the stuck flag waking it again.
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
    inner.apply(owner, &rig.id, &sleeping, Instant::now());
    assert!(live.asleep.load(Ordering::SeqCst));
    let _ = std::fs::remove_dir_all(&rig.env.data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sleeping_sessions_history_waits_out_a_gateway_blip() {
    let rig = running().await;
    // Gateway answers 503 for a moment, then is back: the read asks again and gets the page.
    rig.gateway.refuse(Some((503, "overloaded")));
    let read = rig.cloud.history(&rig.id, "t_1", history::Page::Tail, 50);
    let back = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        rig.gateway.refuse(None);
    };
    let (read, ()) = futures::join!(read, back);
    assert!(read.is_ok(), "{read:?}");

    // A refusal that lasts fails at once, with no wait.
    rig.gateway.refuse(Some((403, "forbidden")));
    let asked = Instant::now();
    let refused = rig.cloud.history(&rig.id, "t_1", history::Page::Tail, 50).await;
    assert!(refused.is_err());
    assert!(asked.elapsed() < Duration::from_millis(250), "{:?}", asked.elapsed());
    let _ = std::fs::remove_dir_all(&rig.env.data);
}
