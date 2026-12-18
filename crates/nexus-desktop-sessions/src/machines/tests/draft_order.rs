use super::*;
use crate::stream::{self, DraftStore};

async fn disconnect_after_tracking(fake: &Fake, machines: &Machines, remote: &Remote, known: &str) {
    until("relay has a catch-up cursor", || remote.holds(known)).await;
    fake.up.store(false, Ordering::SeqCst);
    remote.drop_connection();
    until("offline", || matches!(status(machines), Status::Unreachable { .. })).await;
}

async fn reconnect_with_catch_up_held(fake: &Fake, machines: &Machines, machine: &str) {
    fake.late_events.store(true, Ordering::SeqCst);
    fake.up.store(true, Ordering::SeqCst);
    machines.reconnect(machine).expect("reconnect");
    tokio::time::timeout(Duration::from_secs(5), fake.events_held.notified())
        .await
        .expect("catch-up response held");
}

fn turn_end(thread: &str) -> Value {
    json!({
        "threadId": thread, "seq": 2, "at": 2,
        "event": {"kind": "turnEnd", "turnId": "old", "status": "interrupted", "durationMs": 0}
    })
}

fn child_delta(fake: &Fake, thread: &str, text: &str, offset: Option<u64>) {
    fake.push(
        "wb:delta",
        json!({"threadId":thread, "id":"child", "parent":"call", "text":text, "offset":offset}),
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn catch_up_retires_at_the_queued_boundary_and_skips_later_duplicates() {
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let machine = "draft-catch-up";
    let store = DraftStore::Machine(machine.into());
    let thread = "t-catch-up-draft-order";
    machines.sync(&settings(&[(machine, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(machine).expect("machine remote");
    fake.push_event(thread, json!({"kind":"notice", "text":"Before reconnect"}));
    disconnect_after_tracking(&fake, &machines, &remote, thread).await;

    let end = turn_end(thread);
    let task_end = json!({
        "threadId": thread, "seq": 3, "at": 3,
        "event": {"kind": "task", "taskId": "done", "toolUseId": "done-call",
                  "status": "completed", "description": "Finished"}
    });
    fake.host
        .lock()
        .expect("fake host")
        .events
        .extend([end.clone(), task_end.clone()]);
    reconnect_with_catch_up_held(&fake, &machines, machine).await;
    fake.push_delta(thread, "lead", "Queued old lead", None);
    child_delta(&fake, thread, "Child", None);
    fake.push("wb:event", end.clone());
    fake.push(
        "wb:delta",
        json!({"threadId":thread, "id":"child", "parent":"done-call", "text":"Queued old child"}),
    );
    fake.push("wb:event", task_end);
    child_delta(&fake, thread, " continues", Some(5));
    fake.release.notify_one();
    until("queued pushes reached Desktop", || {
        stream::agent_texts(&store, thread, ["call"]) == [("call".into(), "Child continues".into())]
    })
    .await;
    assert_eq!(stream::text(&store, thread), None);
    assert!(stream::agent_texts(&store, thread, ["done-call"]).is_empty());

    fake.push_event(thread, json!({"kind":"turnStart", "turnId":"new"}));
    fake.push_delta(thread, "lead", "New lead", None);
    fake.push("wb:event", end);
    child_delta(&fake, thread, " too", Some(15));
    until("late duplicate passed through the relay", || {
        stream::agent_texts(&store, thread, ["call"]) == [("call".into(), "Child continues too".into())]
    })
    .await;
    assert_eq!(stream::text(&store, thread).as_deref(), Some("New lead"));
    machines.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_during_another_threads_catch_up_retires_at_the_queued_boundary() {
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let machine = "draft-page";
    let store = DraftStore::Machine(machine.into());
    let thread = "t-page-draft-order";
    machines.sync(&settings(&[(machine, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(machine).expect("machine remote");
    let known = "t-known";
    fake.push_event(known, json!({"kind":"notice", "text":"Before reconnect"}));
    disconnect_after_tracking(&fake, &machines, &remote, known).await;
    reconnect_with_catch_up_held(&fake, &machines, machine).await;
    assert!(!remote.holds(thread));

    let end = turn_end(thread);
    fake.host.lock().expect("fake host").events.push(end.clone());
    fake.push_delta(thread, "lead", "Queued old lead", None);
    fake.push("wb:event", end);
    child_delta(&fake, thread, "Child", None);

    let page = tokio::time::timeout(
        Duration::from_secs(5),
        remote.call("wb_thread_page", json!({"threadId":thread, "limit":1})),
    )
    .await
    .expect("page responds during catch-up")
    .expect("thread page");
    assert_eq!(page["events"][0]["seq"], 2);
    assert!(remote.holds(thread));
    fake.release.notify_one();
    until("queued pushes reached Desktop", || {
        stream::agent_texts(&store, thread, ["call"]) == [("call".into(), "Child".into())]
    })
    .await;
    assert_eq!(stream::text(&store, thread), None);
    machines.shutdown();
}
