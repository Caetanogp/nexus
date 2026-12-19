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

    until("the session applied the latest page", || {
        machines
            .transcript(machine, thread, false)
            .is_some_and(|read| read.is_ok_and(|read| read.last == 2))
    })
    .await;
    assert!(remote.holds(thread));
    fake.release.notify_one();
    until("queued pushes reached Desktop", || {
        stream::agent_texts(&store, thread, ["call"]) == [("call".into(), "Child".into())]
    })
    .await;
    assert_eq!(stream::text(&store, thread), None);
    machines.shutdown();
}

async fn side_read_keeps_live_rows(call: &'static str, machine: &str) {
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let thread = "t-side-read-cursor";
    let store = DraftStore::Machine(machine.into());
    machines.sync(&settings(&[(machine, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    fake.push_event(thread, json!({"kind":"notice", "text":"Before the side read"}));
    until("transcript open", || {
        machines
            .transcript(machine, thread, false)
            .is_some_and(|read| read.is_ok())
    })
    .await;
    fake.push_delta(thread, "lead", "Hello", None);
    until("visible lead draft", || {
        stream::text(&store, thread).as_deref() == Some("Hello")
    })
    .await;
    let final_row = json!({
        "threadId": thread, "seq": 2, "at": 2,
        "event": {"kind": "text", "id": "lead", "text": "Hello there"}
    });
    fake.host.lock().expect("fake host").events.push(final_row.clone());
    let read = machines
        .call(machine, call, json!({"threadId":thread, "afterSeq":1, "limit":1}))
        .await
        .expect("side call answered")
        .expect("side read");
    let rows = read.get("events").unwrap_or(&read);
    assert_eq!(rows[0]["seq"], 2);
    assert_eq!(stream::text(&store, thread).as_deref(), Some("Hello"));
    fake.push("wb:event", final_row);
    until("the live final row reached the open transcript", || {
        machines
            .transcript(machine, thread, false)
            .is_some_and(|read| read.is_ok_and(|read| read.last == 2))
    })
    .await;
    assert_eq!(stream::text(&store, thread), None);
    machines.shutdown();
}

#[tokio::test]
async fn agents_poll_read_keeps_the_live_final_row() {
    side_read_keeps_live_rows("wb_thread_events", "agents-poll-cursor").await;
}

#[tokio::test]
async fn side_pane_page_keeps_the_live_final_row() {
    side_read_keeps_live_rows("wb_thread_page", "side-pane-cursor").await;
}

#[tokio::test]
async fn a_page_applied_after_the_socket_drops_advances_catch_up() {
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let machine = "late-page-cursor";
    let thread = "t-late-page";
    fake.push_event(thread, json!({"kind":"notice", "text":"Read from the old socket"}));
    machines.sync(&settings(&[(machine, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(machine).expect("remote");
    let caller = machines.caller(machine).expect("machine caller");
    let page = remote_page(&caller, thread, None);
    tokio::pin!(page);
    assert!(futures::poll!(&mut page).is_pending());
    tokio::time::timeout(Duration::from_secs(5), fake.page_sent.notified())
        .await
        .expect("page sent");
    // A later push reaches Desktop only after Remote's receiver has queued the page answer.
    fake.push("wb:thread", super::thread("t-fence", "idle"));
    until("the answer reached the old connection", || {
        machines.thread(machine, "t-fence").is_some()
    })
    .await;
    fake.up.store(false, Ordering::SeqCst);
    remote.drop_connection();
    let page = page.await.expect("page answered before the drop");
    assert!(!remote.holds(thread));
    machines
        .with_server(machine, |server| {
            page.apply(thread, server.followed.entry(thread.into()).or_default(), false);
        })
        .expect("accept the page in the transcript");
    assert!(
        remote.holds(thread),
        "the applied page registers the session for catch-up"
    );
    fake.push_event(thread, json!({"kind":"notice", "text":"Logged while offline"}));
    fake.up.store(true, Ordering::SeqCst);
    machines.reconnect(machine).expect("reconnect the machine");
    until("the offline row reached the transcript", || {
        machines
            .transcript(machine, thread, false)
            .is_some_and(|read| read.is_ok_and(|read| read.last == 2))
    })
    .await;
    let service = fake.host.lock().expect("fake host");
    let reads: Vec<_> = service
        .events_reads
        .iter()
        .filter(|(id, _)| id == thread)
        .map(|(_, after)| *after)
        .collect();
    assert_eq!(reads, [1], "catch-up asks only for rows after the applied page");
    drop(service);
    machines.shutdown();
}

#[tokio::test]
async fn an_unpaged_thread_catches_up_after_its_first_live_row() {
    let fake = Fake::new(PROTOCOL);
    let machines = machines(&fake);
    let machine = "unpaged-wire-cursor";
    let thread = "t-unpaged-wire";
    machines.sync(&settings(&[(machine, "me@box")]));
    until("connected", || matches!(status(&machines), Status::Connected { .. })).await;
    let remote = machines.remote(machine).expect("remote");
    assert!(!remote.holds(thread));
    fake.push(
        "wb:event",
        json!({
            "threadId": thread, "seq": 500, "at": 500,
            "event": {"kind": "notice", "text": "First live row"}
        }),
    );
    disconnect_after_tracking(&fake, &machines, &remote, thread).await;

    fake.up.store(true, Ordering::SeqCst);
    machines.reconnect(machine).expect("reconnect the machine");
    until("catch-up requested the unpaged thread", || {
        fake.host
            .lock()
            .expect("fake host")
            .events_reads
            .iter()
            .any(|(id, _)| id == thread)
    })
    .await;
    assert_eq!(
        fake.host.lock().expect("fake host").events_reads,
        [(thread.into(), 500)]
    );
    machines.shutdown();
}
