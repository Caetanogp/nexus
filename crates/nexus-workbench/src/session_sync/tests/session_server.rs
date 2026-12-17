//! Sessions the session server holds: sealed sync leaves them alone, and takes them back when Gateway refuses the
//! `serve` socket.
use super::*;

#[tokio::test]
async fn a_held_session_stays_off_sealed_sync_and_comes_back_whole_when_gateway_refuses() {
    let f = Fixture::new();
    f.thread("a");
    f.event("a", "one");
    assert_eq!(f.wb.sync_sessions_once().await.confirmed_events, 1, "sealed first");
    let old = f.target("a").sync_id;

    // This computer serves its sessions; the serve socket put "a" on the session server and deleted its sealed copy.
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    f.wb.answer_remote_control(true, Some(crate::now_ms())).expect("yes");
    let identity = f.backend.identity.clone();
    f.wb.store().keep_served(&identity, &old, "a").expect("kept");
    f.backend.delete(&old).await.expect("sealed copy gone");
    f.wb.store().mark_sealed_deleted(&identity, &old).expect("marked");

    // New events upload to the session server only, and the sealed copy's deletion deletes nothing here.
    f.event("a", "two");
    *f.backend.archives.lock().expect("archives") = Some(HashMap::new());
    let attempts = f.backend.attempts().len();
    f.ready();
    assert_eq!(f.wb.sync_sessions_once().await.confirmed_events, 0);
    assert_eq!(f.wb.sync_archives_once().await, 0);
    assert!(f.wb.has_thread("a"), "never deleted as if deleted elsewhere");
    assert_eq!(f.backend.attempts().len(), attempts, "no sealed upload");

    // An end-to-end org: Gateway refuses the socket, and the session seals again, whole, under a new id.
    let refused = crate::device_link::serve::tagged(&identity, "refused:end_to_end_org");
    f.wb.store()
        .set_link_setting(crate::device_link::serve::STATE_KEY, &refused)
        .expect("refused");
    f.ready();
    assert_eq!(f.wb.sync_sessions_once().await.confirmed_events, 2);
    let new = f.target("a").sync_id;
    assert_ne!(new, old);
    assert!(f.wb.store().kept(&identity).expect("kept").is_empty());
}

#[tokio::test]
async fn a_session_bound_again_deletes_its_old_server_copy_until_gateway_takes_it() {
    let f = Fixture::new();
    f.thread("a");
    f.thread("b");
    let identity = f.backend.identity.clone();
    let (a, b) = (f.target("a").sync_id, f.target("b").sync_id);
    for (sync_id, local) in [(&a, "a"), (&b, "b")] {
        f.wb.store().keep_served(&identity, sync_id, local).expect("kept");
    }
    // Only "a" lost its sealed copy, so only "a" binds again under a new id.
    f.wb.store().mark_sealed_deleted(&identity, &a).expect("marked");
    assert_eq!(f.wb.store().release_served(&identity).expect("released"), 2);
    assert_ne!(f.target("a").sync_id, a);
    assert_eq!(f.target("b").sync_id, b);

    // Gateway fails once: the old copy stays listed, and the next pass deletes it.
    let wb = &f.wb;
    f.backend.fail_served_deletes.store(true, Ordering::SeqCst);
    assert_eq!(wb.delete_old_server_copies(f.backend.as_ref(), "computer").await, 1);
    f.backend.fail_served_deletes.store(false, Ordering::SeqCst);
    assert_eq!(wb.delete_old_server_copies(f.backend.as_ref(), "computer").await, 0);
    assert_eq!(wb.delete_old_server_copies(f.backend.as_ref(), "computer").await, 0);
    let asked = f.backend.served_deletes.lock().expect("served deletes").clone();
    assert_eq!(asked, vec![format!("computer/{a}"), format!("computer/{a}")]);
}

#[tokio::test]
async fn turning_remote_control_off_gives_held_sessions_back_to_sealed_sync() {
    let f = Fixture::new();
    f.thread("a");
    f.event("a", "one");
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    f.wb.answer_remote_control(true, Some(crate::now_ms())).expect("yes");
    let identity = f.backend.identity.clone();
    let sync_id = f.target("a").sync_id;
    f.wb.store().keep_served(&identity, &sync_id, "a").expect("kept");
    assert_eq!(
        f.wb.sync_sessions_once().await.confirmed_events,
        0,
        "held: nothing sealed"
    );

    // Its sealed copy was never deleted, so it goes on under the same id.
    f.wb.set_code_control(false).expect("off");
    f.ready();
    assert_eq!(f.wb.sync_sessions_once().await.confirmed_events, 1);
    assert_eq!(f.target("a").sync_id, sync_id);
    assert!(f.wb.store().kept(&identity).expect("kept").is_empty());
}
