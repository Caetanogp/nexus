//! The keys an approval carries: the running threads first, then the newest, and the rest through the backfill.
use super::*;

/// `ids` synced, each with one confirmed event, the first the most recently updated.
fn synced(f: &Fixture, ids: &[&str], running: &[&str]) {
    for id in ids {
        let mut record = record(id, &f.backend.identity.scope);
        if running.contains(id) {
            record.summary.status = ThreadStatus::Running;
        }
        f.wb.store().insert_thread(&record).expect("thread");
        f.wb.register_session_sync(id, Some(&f.backend.identity));
        f.event(id, "history");
    }
}

async fn upload_all(f: &Fixture, ids: &[&str]) {
    while f.wb.sync_sessions_once().await.confirmed_events > 0 {}
    for (age, id) in ids.iter().enumerate() {
        assert_eq!(f.target(id).confirmed, 1);
        f.wb.store().sync_test_write(
            "update threads set updated_at = ?2 where id = ?1",
            rusqlite::params![id, 1_000_000 - age as i64],
        );
    }
}

#[tokio::test]
async fn an_approval_carries_the_running_threads_keys_first_and_queues_the_rest() {
    let f = Fixture::new();
    let ids = ["newest", "older", "busy", "oldest"];
    synced(&f, &ids, &["busy"]);
    upload_all(&f, &ids).await;
    let device = ApprovalDevice {
        id: "dev_phone".into(),
        encryption_key: "e".into(),
        signing_key: "s".into(),
    };
    let keys = f.wb.approval_keys(device).await.expect("approval keys");
    let sync = |id: &str| f.target(id).sync_id;
    assert_eq!(
        f.backend.approval_orders.lock().expect("orders")[0],
        [sync("busy"), sync("newest"), sync("older"), sync("oldest")],
        "the running thread first, then the newest"
    );
    assert_eq!(keys.keys.len(), 2, "what fits in the approval");

    // Gateway took the approval: the versions sent count as held, and the rest goes through the backfill at once.
    *f.backend.lacking.lock().expect("lacking") = vec![sync("older"), sync("oldest")];
    let before = f.backend.key_calls.load(Ordering::SeqCst);
    keys.approved();
    assert_eq!(
        f.backend.approvals.lock().expect("approvals")[0],
        ("dev_phone".to_string(), vec![(sync("busy"), 0), (sync("newest"), 0)])
    );
    assert!(f.wb.sync_sessions_once().await.failures.is_empty());
    assert_eq!(
        f.backend.key_calls.load(Ordering::SeqCst),
        before + 2,
        "the two threads the approval did not carry"
    );
}
