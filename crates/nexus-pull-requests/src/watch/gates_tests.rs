//! "Watch pull requests" and "Settle merged sessions", both off by default: what the watch does with each off and on.

use std::sync::Mutex;

use nexus_desktop_core::notify::Notifier;
use serde_json::json;

use super::*;

const MERGED: &str = "https://github.com/example/repo/pull/7";

struct Inner {
    watches: Watches,
    settings: Mutex<Settings>,
    threads: Vec<ThreadSummary>,
    /// Each `settle_merged` the watch asked for: the session, the number and whether it archives.
    settled: Mutex<Vec<(String, u64, bool)>>,
    notified: Mutex<usize>,
}

/// A shell with one shared-folder session whose agent opened pull request 7.
#[derive(Clone)]
struct Fake(Arc<Inner>);

impl Fake {
    fn new(settings: Settings) -> Fake {
        let thread: ThreadSummary = serde_json::from_value(json!({
            "id": "s1", "projectId": "", "title": "Session", "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
            "parentThreadId": null, "pullRequests": [MERGED],
        }))
        .expect("a session reads");
        Fake(Arc::new(Inner {
            watches: Watches::default(),
            settings: Mutex::new(settings),
            threads: vec![thread],
            settled: Mutex::default(),
            notified: Mutex::default(),
        }))
    }

    /// The watch's last read of the session: pull request 7, merged.
    fn read_merged(&self) {
        change(self, "s1", |state| {
            let status = PullRequestStatus {
                number: 7,
                title: "Fix the thing".into(),
                url: MERGED.into(),
                draft: false,
                state: "MERGED".into(),
                checks: Vec::new(),
                review_decision: None,
                reviews: Vec::new(),
                mergeable: "MERGEABLE".into(),
                host: nexus_workbench::source_host::Host::GitHub,
                head_branch: String::new(),
                base_branch: String::new(),
                comments: Vec::new(),
            };
            upsert(&mut state.pulls, &status);
            state.status = Some(status);
        });
    }

    fn settled(&self) -> Vec<(String, u64, bool)> {
        self.0.settled.lock().expect("lock").clone()
    }
}

impl Notifier for Fake {
    fn looking_at(&self, _: &str) -> bool {
        false
    }

    fn show(&self, _: Option<&str>, _: &str, _: &str, _: &str) {
        *self.0.notified.lock().expect("lock") += 1;
    }
}

impl Shell for Fake {
    fn watches(&self) -> Option<&Watches> {
        Some(&self.0.watches)
    }

    fn emit(&self, _: &PullWatch) {}

    fn settings(&self) -> Settings {
        self.0.settings.lock().expect("lock").clone()
    }

    fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let mut settings = self.0.settings.lock().expect("lock");
        change(&mut settings);
        Ok(settings.clone())
    }

    fn workbench(&self) -> Option<Workbench> {
        None
    }

    fn threads(&self) -> Option<Vec<ThreadSummary>> {
        Some(self.0.threads.clone())
    }

    fn settle_merged(&self, thread_id: &str, number: u64, archive: bool) -> Changed {
        self.0
            .settled
            .lock()
            .expect("lock")
            .push((thread_id.to_string(), number, archive));
        Box::pin(async { Ok(()) })
    }

    fn agent_path(&self) -> String {
        String::new()
    }

    /// Nothing runs in the background: each test drives what it checks.
    fn spawn(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {}
}

fn settings(watch: bool, settle: bool) -> Settings {
    Settings {
        watch_pull_requests: Some(watch),
        settle_merged: Some(settle),
        ..Settings::default()
    }
}

#[test]
fn a_session_is_watched_only_when_the_setting_or_the_person_asks() {
    let off = Settings::default();
    assert!(!watched(&off, &AutoWake::default()), "off by default");
    assert!(watched(&settings(true, false), &AutoWake::default()));
    let agent = AutoWake {
        agent: true,
        ..AutoWake::default()
    };
    assert!(!watched(&off, &agent), "the agent's own watch waits for the switch");
    assert!(!in_force(&off, agent.clone()).agent, "and wakes no agent");
    assert!(in_force(&settings(true, false), agent).agent, "on, it does");
    let person = AutoWake {
        watch: true,
        ..AutoWake::default()
    };
    assert!(watched(&off, &person), "Watch this one");
    assert!(tells_person(&off, &person));
    let switch = AutoWake {
        on: true,
        ..AutoWake::default()
    };
    assert!(
        !watched(&off, &switch),
        "the send-on-its-own switch alone waits for a watch"
    );
}

#[tokio::test]
async fn a_merge_settles_the_session_only_with_settle_merged_sessions_on() {
    let fake = Fake::new(Settings::default());
    fake.read_merged();
    settle(&fake, "s1").await;
    assert!(fake.settled().is_empty(), "off by default: the person settles it");

    let fake = Fake::new(settings(false, true));
    fake.read_merged();
    settle(&fake, "s1").await;
    assert_eq!(fake.settled(), vec![("s1".to_string(), 7, false)]);

    let mut archive = settings(false, true);
    archive.archive_merged = Some(true);
    let fake = Fake::new(archive);
    fake.read_merged();
    settle(&fake, "s1").await;
    assert_eq!(
        fake.settled(),
        vec![("s1".to_string(), 7, true)],
        "Archive instead of Settle"
    );
}

#[tokio::test]
async fn a_watch_ends_once_nobody_asks_for_it() {
    let fake = Fake::new(Settings::default());
    let mut watch = Watch::default();
    assert_eq!(tick(&fake, "s1", &mut watch).await, None);
    assert_eq!(*fake.0.notified.lock().expect("lock"), 0, "nothing told");
}

#[test]
fn a_turn_end_reads_nothing_with_both_off() {
    let fake = Fake::new(Settings::default());
    turn_ended(&fake, "s1");
    let registry = registry(&fake).expect("registry");
    assert!(registry.running.is_empty(), "no watch starts");
    assert!(!registry.probed.contains_key("s1"), "no look");
}

#[test]
fn a_turn_end_starts_the_watch_with_it_on() {
    let fake = Fake::new(settings(true, false));
    turn_ended(&fake, "s1");
    let registry = registry(&fake).expect("registry");
    assert!(registry.running.contains_key("s1"));
}

fn call(tool: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {}}})
}

#[tokio::test]
async fn an_agent_cannot_arm_a_watch_while_watch_pull_requests_is_off() {
    let fake = Fake::new(Settings::default());
    let answer = answer(&fake, "s1", &call("watch_pull_request")).await;
    assert_eq!(answer["result"]["isError"], true);
    let text = answer["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("\"Watch pull requests\""), "{text}");
    assert!(!fake.settings().pull_request_wakes.contains_key("s1"), "nothing saved");
    assert!(registry(&fake).expect("registry").running.is_empty(), "no watch starts");
}

#[tokio::test]
async fn an_agent_watch_armed_before_the_switch_went_off_does_nothing_and_can_still_be_stopped() {
    let mut off = Settings::default();
    off.pull_request_wakes.insert(
        "s1".into(),
        AutoWake {
            agent: true,
            ..AutoWake::default()
        },
    );
    let fake = Fake::new(off);
    let state = with_switch(
        &fake,
        PullWatch {
            thread_id: "s1".into(),
            ..PullWatch::default()
        },
    );
    assert!(!state.agent_watch && !state.watch_on, "the card shows no agent watch");
    let mut watch = Watch::default();
    assert_eq!(tick(&fake, "s1", &mut watch).await, None, "its watch ends");

    let answer = answer(&fake, "s1", &call("unwatch_pull_request")).await;
    assert_eq!(answer["result"]["isError"], false);
    assert!(
        !fake.settings().pull_request_wakes.contains_key("s1"),
        "unwatch clears what was saved"
    );
}

#[test]
fn watch_this_one_is_saved_and_shown() {
    let fake = Fake::new(Settings::default());
    let state = set_person_watch(&fake, "s1", true).expect("saved");
    assert!(state.person_watch && state.watch_on);
    assert!(fake.settings().pull_request_wakes["s1"].watch);
    assert!(registry(&fake).expect("registry").running.contains_key("s1"));
    let state = set_person_watch(&fake, "s1", false).expect("saved");
    assert!(!state.person_watch && !state.watch_on);
    assert!(
        !fake.settings().pull_request_wakes.contains_key("s1"),
        "an entry with nothing in it is dropped"
    );
}
