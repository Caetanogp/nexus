//! Forwarding beside the upload pass.
use super::*;

#[tokio::test]
async fn a_failed_forward_is_tried_again_after_a_wait() {
    let f = Fixture::new();
    *f.backend.forwardable.lock().expect("plan") = vec!["a".into(), "b".into()];
    *f.backend.forward_fails.lock().expect("fails") = vec!["b".into()];
    f.wb.forward_keys_once().await;
    assert_eq!(f.backend.forwarded.lock().expect("forwarded")[0], ["a", "b"]);

    // Not before its wait; then only the failed thread, without a new plan.
    f.wb.forward_keys_once().await;
    assert_eq!(f.backend.forwarded.lock().expect("forwarded").len(), 1);
    for retry in f.wb.inner.session_forwarding.lock().await.retry.values_mut() {
        retry.1 = Instant::now();
    }
    f.wb.forward_keys_once().await;
    assert_eq!(f.backend.forwarded.lock().expect("forwarded")[1], ["b"]);
    assert_eq!(f.backend.plans.load(Ordering::SeqCst), 1, "one plan per trust change");

    // It went: nothing is due any more.
    f.wb.forward_keys_once().await;
    assert_eq!(f.backend.forwarded.lock().expect("forwarded").len(), 2);
    assert!(f.wb.inner.session_forwarding.lock().await.retry.is_empty());

    // A device joins: one new plan.
    f.backend.gained.fetch_add(1, Ordering::SeqCst);
    f.wb.forward_keys_once().await;
    assert_eq!(f.backend.plans.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn forwarding_never_holds_the_upload_pass() {
    let f = Fixture::new();
    f.thread("t");
    f.event("t", "hello");
    *f.backend.forwardable.lock().expect("plan") = vec!["other".into()];
    f.backend.forward_gate.store(true, Ordering::SeqCst);
    let wb = f.wb.clone();
    let forwarding = nexus_task::spawn(async move { wb.forward_keys_once().await });
    f.backend.forward_entered.notified().await;

    // A forward hangs on Gateway: an upload pass still runs to the end.
    let report = tokio::time::timeout(Duration::from_secs(5), f.wb.sync_sessions_once())
        .await
        .expect("the pass does not wait for forwarding");
    assert_eq!(report.confirmed_events, 1);

    f.backend.forward_resume.notify_one();
    forwarding.await.expect("forwarding");
    assert_eq!(f.backend.forwarded.lock().expect("forwarded")[0], ["other"]);
}
