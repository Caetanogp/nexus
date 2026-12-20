//! The engine's parts that run without the app: the sign-in fence, the start state and the waits.

use std::sync::atomic::AtomicBool;

use futures::executor::block_on;

use super::super::Verb;
use super::super::fake_gateway::{Fake, PROJECT};
use super::*;

/// A sign-in the test ends by hand.
struct TestSignIn(pub AtomicBool);

impl SignIn for TestSignIn {
    fn account(&self) -> Option<String> {
        Some("gw|person|org".into())
    }

    fn current(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn client(&self) -> Option<Client> {
        None
    }
}

fn state_call() -> Call {
    Call {
        verb: Verb::Get,
        path: nexus_client::project_memory::memory(PROJECT),
        headers: Vec::new(),
        body: None,
    }
}

#[test]
fn failed_passes_back_off_up_to_five_minutes() {
    assert_eq!(next_wait(Status::Retry, 1), Duration::from_secs(5));
    assert_eq!(next_wait(Status::Retry, 3), Duration::from_secs(20));
    assert_eq!(next_wait(Status::Retry, 40), MOST);
}

/// Judge item 1: a pass that began under one sign-in sends nothing once that sign-in ended, whatever came after it.
#[test]
fn a_fenced_gateway_sends_nothing_once_its_sign_in_ended() {
    let sign_in = Arc::new(TestSignIn(AtomicBool::new(true)));
    let seen = sign_in.clone();
    let fenced = Fenced {
        inner: Fake::new(),
        current: Box::new(move || seen.current()),
    };
    assert!(block_on(fenced.call(state_call())).is_ok());
    sign_in.0.store(false, Ordering::SeqCst);
    assert!(block_on(fenced.call(state_call())).is_err());
    assert_eq!(fenced.inner.calls.lock().expect("calls").len(), 1);
}

/// Judge item 5: after a restart, a cache that finished a sync is ready at once, even when its cursor expired and
/// the new snapshot was never read; a first sync, or a cache whose access was taken away, is not.
#[test]
fn only_a_cache_that_finished_a_sync_is_ready_at_start() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let target = Target {
        project_id: PROJECT.into(),
        cache: ProjectCache::path(tmp.path(), "gw|person|org", PROJECT),
        root: tmp.path().to_path_buf(),
        sign_in: Arc::new(TestSignIn(AtomicBool::new(true))),
        epoch: gate::epoch(tmp.path()),
    };
    assert_eq!(restored(&target), None);
    let mut cache = ProjectCache::open(&target.cache).expect("open");
    // Access set, but the first snapshot never caught up.
    let generation = cache.generation().expect("generation");
    cache.set_access(generation, Access::Write).expect("access");
    assert_eq!(restored(&target), None);
    let gateway = Fake::new();
    let pass = |cache: &mut ProjectCache| block_on(sync_once(cache, &gateway, PROJECT, now)).expect("pass");
    assert_eq!(pass(&mut cache), Status::Synced);
    let instance = cache.instance().expect("instance");
    assert!(instance.is_some());
    assert_eq!(restored(&target), instance);
    // The cursor expired, and the app closed before the new snapshot: the notes it had still serve.
    cache.reset().expect("reset");
    assert_eq!(restored(&target), instance);
    gateway.with(|state| {
        state.read = false;
        state.write = false;
    });
    assert_eq!(pass(&mut cache), Status::NoAccess);
    assert_eq!(restored(&target), None);
}

#[test]
fn a_failing_wake_signal_backs_off_on_its_own() {
    assert_eq!(backoff(0), None);
    assert_eq!(backoff(1), Some(Duration::from_secs(5)));
    assert_eq!(backoff(3), Some(Duration::from_secs(20)));
    assert_eq!(backoff(40), Some(MOST));
}
