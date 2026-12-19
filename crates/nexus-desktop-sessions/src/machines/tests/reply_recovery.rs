use super::*;
use crate::stream::{self, DraftSource, DraftStore};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconnect_rearms_only_withdrawn_drafts_without_consuming_history() {
    const MACHINE: &str = "reply-recovery-machine";
    const FOLLOWED: &str = "followed";
    const DELTA_ONLY: &str = "delta-only";
    const UNRELATED: &str = "a-unrelated";

    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let store = DraftStore::Machine(MACHINE.into());
    let text = |thread| stream::text(&store, thread);
    fake.host.lock().expect("lock the fake host for reply recovery").threads = [
        thread(FOLLOWED, "running"),
        thread(DELTA_ONLY, "running"),
        thread(UNRELATED, "idle"),
    ]
    .into_iter()
    .collect();
    machines.sync(&settings(&[(MACHINE, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;

    fake.push_event(FOLLOWED, json!({ "kind": "user", "text": "Give me an answer" }));
    for thread in [FOLLOWED, UNRELATED] {
        until("the first page", || {
            machines
                .transcript(MACHINE, thread, false)
                .is_some_and(|read| read.is_ok())
        })
        .await;
    }
    let remote = machines.remote(MACHINE).expect("get the connected machine relay");
    assert!(remote.holds(FOLLOWED));
    assert!(!remote.holds(DELTA_ONLY));

    let other = DraftSource::Machine("reply-recovery-other-machine".into());
    assert!(stream::delta_from(
        &other,
        &Delta {
            thread_id: DELTA_ONLY.into(),
            id: "same-id".into(),
            text: "Other machine".into(),
            parent: None,
            offset: None,
        },
    ));
    for thread in [FOLLOWED, DELTA_ONLY] {
        fake.push_delta(thread, "same-id", "Before", None);
    }
    until("both drafts", || {
        [FOLLOWED, DELTA_ONLY]
            .into_iter()
            .all(|thread| text(thread).as_deref() == Some("Before"))
    })
    .await;

    remote.drop_connection();
    until("both drafts withdrawn", || {
        matches!(status(&machines), Status::Unreachable { .. })
            && text(FOLLOWED).is_none()
            && text(DELTA_ONLY).is_none()
    })
    .await;
    assert_eq!(
        stream::text(&other.store(), DELTA_ONLY).as_deref(),
        Some("Other machine")
    );

    let durable = json!({ "threadId": FOLLOWED, "seq": 2, "at": 2, "event": { "kind": "user", "text": "Keep this" } });
    {
        let mut host = fake.host.lock().expect("lock the fake host for reply recovery");
        host.reply_refresh_event = Some(durable.clone());
        for thread in [FOLLOWED, DELTA_ONLY, UNRELATED] {
            host.reply_drafts.insert(
                thread.into(),
                json!({ "threadId": thread, "id": "same-id", "text": "Wide 🦀", "parent": null, "offset": null }),
            );
        }
    }
    machines.reconnect(MACHINE).expect("request a machine reconnect");
    until("both full replies", || {
        [FOLLOWED, DELTA_ONLY]
            .into_iter()
            .all(|thread| text(thread).as_deref() == Some("Wide 🦀"))
    })
    .await;
    assert!(!remote.holds(DELTA_ONLY));

    // A latest page can see an event before the relay sees its durable push.
    fake.push("wb:event", durable);
    until("the durable event was delivered", || {
        machines
            .transcript(MACHINE, FOLLOWED, false)
            .is_some_and(|read| read.is_ok_and(|read| read.last == 2))
    })
    .await;
    for thread in [FOLLOWED, DELTA_ONLY] {
        fake.push_delta(thread, "same-id", " reply", Some(7));
    }
    until("both suffixes append to their full replies", || {
        [FOLLOWED, DELTA_ONLY]
            .into_iter()
            .all(|thread| text(thread).as_deref() == Some("Wide 🦀 reply"))
    })
    .await;
    assert_eq!(
        fake.host
            .lock()
            .expect("lock the fake host for reply recovery")
            .reply_refreshes,
        [DELTA_ONLY, FOLLOWED]
    );
    assert_eq!(text(UNRELATED), None);
    assert_eq!(
        stream::text(&other.store(), DELTA_ONLY).as_deref(),
        Some("Other machine")
    );
    assert!(stream::clear_source(&other));
    machines.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_disconnect_before_the_full_push_rearms_the_delta_only_reply_again() {
    const MACHINE: &str = "reply-recovery-second-drop";
    const REPLY: &str = "a-delta-only";
    const FENCE: &str = "z-next-refresh";
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let store = DraftStore::Machine(MACHINE.into());
    {
        let mut host = fake.host.lock().expect("lock the fake host for reply recovery");
        host.threads = [REPLY, FENCE].into_iter().map(|id| thread(id, "running")).collect();
        for id in [REPLY, FENCE] {
            host.reply_drafts.insert(
                id.into(),
                json!({ "threadId": id, "id": "reply", "text": "Full reply" }),
            );
        }
        host.withhold_reply_drafts = true;
    }
    machines.sync(&settings(&[(MACHINE, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(MACHINE).expect("get the connected machine relay");
    for id in [REPLY, FENCE] {
        fake.push_delta(id, "reply", "Before", None);
    }
    until("both drafts", || {
        [REPLY, FENCE].into_iter().all(|id| stream::text(&store, id).is_some())
    })
    .await;

    remote.drop_connection();
    until("the drafts withdrew", || {
        matches!(status(&machines), Status::Unreachable { .. })
            && [REPLY, FENCE].into_iter().all(|id| stream::text(&store, id).is_none())
    })
    .await;
    machines.reconnect(MACHINE).expect("request a machine reconnect");
    // Calls are sequential. Seeing the second request means the first page already answered.
    until("the first page answered without a draft", || {
        fake.host
            .lock()
            .expect("lock the fake host for reply recovery")
            .reply_refreshes
            == [REPLY, FENCE]
    })
    .await;
    assert_eq!(stream::text(&store, REPLY), None);
    assert!(!remote.holds(REPLY));

    remote.drop_connection();
    until("the second connection closed", || {
        matches!(status(&machines), Status::Unreachable { .. })
    })
    .await;
    fake.host
        .lock()
        .expect("lock the fake host for reply recovery")
        .withhold_reply_drafts = false;
    machines.reconnect(MACHINE).expect("request a machine reconnect");
    until("the delta-only reply is restored", || {
        stream::text(&store, REPLY).as_deref() == Some("Full reply")
    })
    .await;
    assert!(!remote.holds(REPLY));
    machines.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_that_starts_offline_replays_even_without_a_previous_draft() {
    const MACHINE: &str = "reply-starts-offline";
    const THREAD: &str = "t-reply-starts-offline";
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let store = DraftStore::Machine(MACHINE.into());
    fake.host.lock().expect("fake host").threads = vec![thread(THREAD, "running")];
    machines.sync(&settings(&[(MACHINE, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(MACHINE).expect("remote");
    fake.up.store(false, Ordering::SeqCst);
    remote.drop_connection();
    until("offline", || matches!(status(&machines), Status::Unreachable { .. })).await;
    assert_eq!(stream::text(&store, THREAD), None);
    fake.host.lock().expect("fake host").reply_drafts.insert(
        THREAD.into(),
        json!({"threadId": THREAD, "id": "new", "text": "Started offline"}),
    );
    fake.up.store(true, Ordering::SeqCst);
    machines.reconnect(MACHINE).expect("reconnect");
    until("full reply that started offline", || {
        stream::text(&store, THREAD).as_deref() == Some("Started offline")
    })
    .await;
    fake.push_delta(THREAD, "new", " and kept going", Some(15));
    until("suffix after reconnect", || {
        stream::text(&store, THREAD).as_deref() == Some("Started offline and kept going")
    })
    .await;
    machines.shutdown();
}
