//! Remote control under Gateway's device trust: off until the person turns it on, on this computer.
use super::*;
use crate::session_sync::control_ask::ControllerAnswer;

#[tokio::test]
async fn remote_control_is_off_under_gateway_trust_until_the_person_turns_it_on() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    let identity = f.backend.identity.clone();
    let reads = || f.backend.inbox_reads.load(Ordering::SeqCst);
    // Under approvals it is off until the person turns it on, and no command is read.
    assert!(!f.wb.code_control().expect("settings").enabled);
    f.wb.control_sessions_once().await;
    assert_eq!(reads(), 0);
    // Gateway vouches for the person's devices: still off, and no command is read.
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    assert!(!f.wb.code_control().expect("settings").enabled);
    f.wb.control_sessions_once().await;
    assert_eq!(reads(), 0);
    assert!(
        !f.wb
            .store()
            .control_allows_in(&identity, DeviceTrust::Gateway, "dev_phone")
            .expect("off")
    );
    // The person turns it on: commands are read, but a device Gateway vouches for still needs a yes here.
    f.wb.set_code_control(true).expect("on");
    assert!(f.wb.code_control().expect("settings").enabled);
    f.wb.control_sessions_once().await;
    assert_eq!(reads(), 1);
    assert!(
        !f.wb
            .store()
            .control_allows_in(&identity, DeviceTrust::Gateway, "dev_phone")
            .expect("no grant")
    );
    f.wb.answer_controller("dev_phone", ControllerAnswer::Allow)
        .expect("allowed");
    assert!(
        f.wb.store()
            .control_allows_in(&identity, DeviceTrust::Gateway, "dev_phone")
            .expect("allows")
    );
    // The person turns it off on this computer: it stays off.
    f.wb.set_code_control(false).expect("off");
    assert!(!f.wb.code_control().expect("settings").enabled);
    f.wb.control_sessions_once().await;
    assert_eq!(reads(), 1);
    assert!(
        !f.wb
            .store()
            .control_allows_in(&identity, DeviceTrust::Gateway, "dev_phone")
            .expect("off")
    );
    f.wb.set_code_control(true).expect("on");
    assert!(f.wb.code_control().expect("settings").enabled);
}

/// Runs every action and counts them.
#[derive(Default)]
struct Counted(AtomicUsize);
impl crate::session_sync::control_loop::Performer for Counted {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(
        &'a self,
        _: &'a str,
        _: Option<i64>,
        _: crate::session_sync::control::Action,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

/// Every controller needs a yes given on this computer. A command from a trusted device without one is refused as
/// `not_allowed` and leaves a request; Allow lets it run; Remove refuses it again; nothing Gateway says makes a grant.
#[tokio::test]
async fn a_trusted_device_controls_this_computer_only_after_a_yes_here() {
    let f = Fixture::new();
    f.backend.controls.store(true, Ordering::SeqCst);
    f.backend.gateway_trust.store(true, Ordering::SeqCst);
    f.backend
        .controllers
        .lock()
        .expect("controllers")
        .push("dev_browser".into());
    f.wb.set_code_control(true).expect("on");
    f.thread("local");
    let thread = f.target("local").sync_id;
    let performer = Counted::default();
    let outcome = || async {
        let states = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let recorded = states.clone();
        let record = move |state: &str, reason: Option<&str>| {
            recorded
                .lock()
                .expect("states")
                .push((state.into(), reason.map(String::from)));
        };
        let command = nexus_link::message::Command {
            id: uuid::Uuid::new_v4().to_string(),
            thread_id: thread.clone(),
            action: serde_json::json!({ "kind": "stop" }),
        };
        f.wb.control_direct(f.backend.as_ref(), "dev_browser", command, &performer, &record)
            .await;
        states.lock().expect("states").pop()
    };
    let refused = Some(("rejected".to_string(), Some("not_allowed".to_string())));
    // No grant: refused, and the computer asks the person.
    assert_eq!(outcome().await, refused);
    let asks = f.wb.code_control().expect("settings").asks;
    assert_eq!(
        asks.iter().map(|ask| ask.device_id.as_str()).collect::<Vec<_>>(),
        ["dev_browser"]
    );
    // Gateway vouching again, or a directory read, grants nothing.
    f.wb.control_sessions_once().await;
    assert_eq!(outcome().await, refused);
    // Allow here: it runs.
    f.wb.answer_controller("dev_browser", ControllerAnswer::Allow)
        .expect("allowed");
    assert!(f.wb.code_control().expect("settings").asks.is_empty());
    assert_eq!(outcome().await, Some(("completed".to_string(), None)));
    assert_eq!(performer.0.load(Ordering::SeqCst), 1);
    // Remove here: refused again, and a removed device does not ask by itself.
    f.wb.answer_controller("dev_browser", ControllerAnswer::Remove)
        .expect("removed");
    assert_eq!(outcome().await, refused);
    assert!(f.wb.code_control().expect("settings").asks.is_empty());
    assert_eq!(performer.0.load(Ordering::SeqCst), 1);
}
