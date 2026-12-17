use std::cell::RefCell;
use std::collections::VecDeque;

use nexus_cloud::Error;
use nexus_cloud::desktop::sessions::{CloudSession, State, Target};
use nexus_workbench::event::{Effort, SessionAgent, Via};

use super::*;
use crate::attachments::{Attachment, Draft};
use crate::cloud::waiting::{Message, Push, Waiting};
use crate::code_run::NewSession;

fn start(via: Via) -> CloudStart {
    CloudStart {
        request_id: "req-1".into(),
        repo: "https://github.com/acme/api".into(),
        new: NewSession {
            project_id: String::new(),
            agent: SessionAgent::Claude,
            model: Some("sonnet".into()),
            permission_mode: "default".into(),
            effort: None,
            via,
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: "Fix the login".into(),
            attachments: Default::default(),
        },
        waiting: Waiting::default(),
        run: ProjectRun::new("prj_abcdefabcdef"),
        memory: None,
        account: None,
    }
}

/// The run of a start built by [`start`].
fn run_of(start: &CloudStart) -> ProjectRun {
    start.run.clone()
}

/// A file the person attached.
fn file(name: &str) -> Attachment {
    Attachment {
        id: 1,
        name: name.into(),
        bytes: std::sync::Arc::new(vec![b'a'; 4]),
        media_type: None,
        thumbnail: None,
        artifact: None,
    }
}

fn api(status: u16, code: &str) -> Error {
    Error::Api {
        status,
        code: code.into(),
        message: "raw".into(),
    }
}

fn session(state: State, thread: Option<&str>, error: Option<&str>) -> CloudSession {
    CloudSession {
        id: "cs_1".into(),
        repo: Some("acme/api".into()),
        state,
        thread_id: thread.map(String::from),
        error: error.map(String::from),
        ..CloudSession::default()
    }
}

#[test]
fn the_start_names_the_project_and_the_payer_follows_the_model_chip() {
    let plan = start(Via::Subscription);
    let run = run_of(&plan);
    let asked = ask(&plan, &run);
    assert_eq!(asked.target, Target::Project("prj_abcdefabcdef".into()));
    assert_eq!(asked.key, "req-1", "the request id is the idempotency key");
    assert_eq!(asked.payer, "plan");
    assert!(asked.body().get("repo").is_none(), "never a repository with a project");
    assert_eq!(ask(&start(Via::Nexus), &run).payer, "nexus");
}

/// A start outside a Gateway project names the one repository, with no project id.
#[test]
fn a_repository_start_names_the_repository_alone() {
    let start = start(Via::Nexus);
    let asked = ask(&start, &ProjectRun::repo("acme/api"));
    assert_eq!(asked.target, Target::Repo("acme/api".into()));
    let body = asked.body();
    assert_eq!(body["repo"], "acme/api");
    assert!(body.get("projectId").is_none(), "never a project with a repository");
    assert_eq!(body["prompt"], "Fix the login", "Gateway starts it with the text");
}

/// Files no longer refuse the start: Gateway's start takes the text, and the files follow as the first message.
#[test]
fn a_start_with_files_sends_the_files_as_its_first_message() {
    let mut start = start(Via::Nexus);
    start.new.attachments = Draft {
        images: Vec::new(),
        files: vec![file("notes.txt")],
        upload: None,
    };
    assert_eq!(
        ask(&start, &run_of(&start)).prompt,
        "Fix the login",
        "the first message is the text alone"
    );
    let first = super::first_message(&start.new.attachments).expect("the files go as a message");
    assert_eq!(first.text, "", "Gateway's start carried the text");
    assert_eq!(first.attachments.files.len(), 1);
    assert_eq!(first.attachments.files[0].name, "notes.txt");
    assert!(
        super::first_message(&Draft::default()).is_none(),
        "nothing attached, nothing sent"
    );
}

/// Gateway's start refuses a blank prompt: a start with files and no text asks for them, and one with nothing starts.
#[test]
fn a_start_with_no_text_says_what_it_has() {
    let mut start = start(Via::Nexus);
    start.new.text = "  ".into();
    assert_eq!(ask(&start, &run_of(&start)).prompt, "Start the session.");
    start.new.attachments = Draft {
        images: Vec::new(),
        files: vec![file("notes.txt")],
        upload: None,
    };
    assert_eq!(
        ask(&start, &run_of(&start)).prompt,
        "See the attached files.",
        "the files say it for the person"
    );
    start.new.text = "Fix the login".into();
    assert_eq!(
        ask(&start, &run_of(&start)).prompt,
        "Fix the login",
        "the person's own text goes as it is"
    );
}

#[test]
fn the_project_start_sends_the_composer_mode_and_effort() {
    let mut start = start(Via::Nexus);
    start.new.permission_mode = "plan".into();
    start.new.effort = Some(Effort::High);
    let run = run_of(&start);
    let body = ask(&start, &run).body();
    assert_eq!(body["permissionMode"], "plan");
    assert_eq!(body["effort"], "high");

    start.new.effort = None;
    assert!(ask(&start, &run).body()["effort"].is_null());
}

#[test]
fn every_refusal_says_why_in_words() {
    for (error, says) in [
        (api(409, "github_connection_required"), "Connect GitHub"),
        (api(409, "project_archived"), "archived"),
        (api(409, "project_has_no_repos"), "no repositories"),
        (api(409, "repo_setup_unavailable"), "GitHub App"),
        (api(400, "payer_unsupported"), "Nexus credits"),
        (api(400, "project_id_unsupported"), "Projects are off"),
        (api(429, "cloud_daily_starts"), "today"),
        (api(429, "cloud_machine_limit"), "Archive a cloud session first"),
        (api(429, "cloud_trial_limit"), "cloud machine limit"),
        (api(429, "cloud_trial_busy"), "free cloud machine"),
        (api(402, "payment_past_due"), "past due"),
        (Error::OverBudget, "budget"),
        (api(403, "cloud_not_enabled"), "turned on"),
        (api(403, "forbidden"), "role"),
        (Error::NotFound, "gone"),
        (Error::Network("down".into()), "can't be reached"),
        (Error::Other("raw settings error".into()), "could not start"),
    ] {
        let line = refusal(&error);
        assert!(line.contains(says), "{error:?} said {line:?}");
        assert!(!line.contains("raw"), "{error:?}: Gateway's raw text stays out");
        // The composer's note row does not wrap: with " It runs here now." the line fits New session's width.
        assert!(
            line.chars().count() <= 85,
            "{error:?}: {line:?} is too long for the note row"
        );
    }
    assert!(
        NOT_STARTED.chars().count() <= 85,
        "{NOT_STARTED:?} is too long for the note row"
    );
}

#[test]
fn a_refused_start_is_read_once() {
    let run = ProjectRun::new("prj_abcdefabcdef");
    assert_eq!(refuse(&run, "No.".into()), "No.");
    assert_eq!(run.take_refused().as_deref(), Some("No."));
    assert_eq!(run.take_refused(), None, "Try again starts clean");
}

/// Scripted answers to `GET /v1/sessions/{id}`.
fn script(answers: Vec<Result<CloudSession, Error>>) -> RefCell<VecDeque<Result<CloudSession, Error>>> {
    RefCell::new(answers.into())
}

/// A start's wait, short for tests.
const QUICK: Patience = Patience {
    look: std::time::Duration::from_millis(5),
    most: std::time::Duration::from_millis(60),
};

#[tokio::test]
async fn the_start_waits_for_the_session_on_its_machine_through_blips() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    let answers = script(vec![
        Ok(session(State::Starting, None, None)),
        Err(Error::Network("blip".into())),
        Ok(session(State::Running, Some("th_1"), None)),
    ]);
    let read = || {
        let next = answers.borrow_mut().pop_front();
        async move { next.unwrap_or_else(|| Err(Error::NotFound)) }
    };
    assert_eq!(thread_of(&start, &run, QUICK, read).await, Ok("th_1".into()));
}

#[tokio::test]
async fn an_ended_session_fails_the_start_and_try_again_starts_a_new_one() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    let answers = script(vec![Ok(session(State::Failed, None, Some("setup failed")))]);
    let read = || {
        let next = answers.borrow_mut().pop_front();
        async move { next.unwrap_or_else(|| Err(Error::NotFound)) }
    };
    let failed = thread_of(&start, &run, QUICK, read).await;
    assert!(failed.is_err_and(|error| error.contains("setup failed")));
    assert_eq!(
        ask(&start, &run).key,
        "req-1-1",
        "a new key: the ended session is not answered again"
    );
}

/// Gateway ended the session a start reached: Try again starts another, and that one takes what the person types
/// meanwhile. The ended session's thread goes with it, so nothing goes to a thread that is gone. Gateway's session
/// stays, so an End clicked while the start waited still names this start.
#[tokio::test]
async fn a_replaced_session_leaves_its_thread_and_the_messages_go_to_the_new_one() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    // Session 1: Gateway answered, its machine ran, the host named its thread, and the start sent its messages.
    run.with(|state| {
        state.session = Some("cs_1".into());
        state.machine = Some("cm_1".into());
        state.thread = Some("t_1".into());
    });
    assert!(matches!(start.waiting.push(message("Fix the login")), Push::Queued));
    assert!(start.waiting.next().is_some());
    assert!(start.waiting.next().is_none(), "everything the person typed went");

    // Gateway ended it: the start fails, and Try again asks for a new session.
    let answers = script(vec![Ok(session(State::Failed, None, Some("setup failed")))]);
    let read = || {
        let next = answers.borrow_mut().pop_front();
        async move { next.unwrap_or_else(|| Err(Error::NotFound)) }
    };
    assert!(thread_of(&start, &run, QUICK, read).await.is_err());
    assert_eq!(
        (run.thread(), run.session().as_deref(), run.machine().as_deref()),
        (None, Some("cs_1"), Some("cm_1")),
        "the ended thread goes; Gateway's session and machine stay until the new start names its own"
    );
    assert!(
        start.is_session("cs_1"),
        "an End that named Gateway's session still finds this start"
    );

    // The person types while the new session starts: it waits for the new thread, and that one gets it.
    assert!(
        matches!(start.waiting.push(message("Go on")), Push::Queued),
        "nothing goes to the thread that is gone"
    );
    let answers = script(vec![Ok(session(State::Running, Some("t_2"), None))]);
    let read = || {
        let next = answers.borrow_mut().pop_front();
        async move { next.unwrap_or_else(|| Err(Error::NotFound)) }
    };
    assert_eq!(thread_of(&start, &run, QUICK, read).await, Ok("t_2".into()));
    let sent: Vec<Message> = std::iter::from_fn(|| start.waiting.next()).collect();
    assert_eq!(sent.len(), 1, "the new session gets the message typed while it started");
    assert_eq!(sent[0].text, "Go on");
}

/// A message the person typed into a start.
fn message(text: &str) -> Message {
    Message {
        text: text.into(),
        ..Message::default()
    }
}

#[tokio::test]
async fn a_start_the_person_ended_stops_waiting() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    start.waiting.end();
    let read = || async { Ok(session(State::Starting, None, None)) };
    assert_eq!(thread_of(&start, &run, QUICK, read).await, Err(ENDED.to_string()));
}

#[tokio::test]
async fn a_machine_that_never_starts_the_session_fails_at_the_deadline() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    let read = || async { Ok(session(State::Starting, None, None)) };
    assert_eq!(thread_of(&start, &run, QUICK, read).await, Err(NOT_STARTED.to_string()));
    assert_eq!(
        Patience::START.most,
        std::time::Duration::from_secs(300),
        "five minutes outside tests"
    );
}

#[tokio::test]
async fn a_start_does_not_give_up_while_the_host_runs_the_setup() {
    let start = start(Via::Nexus);
    let run = run_of(&start);
    let setup = |finished: Option<i64>| {
        serde_json::json!({ "start": { "version": 1, "now": 9, "steps": [
            { "id": "setup", "label": "running_setup", "startedAt": 1, "finishedAt": finished }
        ] } })
    };
    run.with_steps(|steps| steps.read(&setup(None), Instant::now()));
    let began = Instant::now();
    let read = || {
        // The setup ends at twice the usual patience, and the host then starts nothing.
        if began.elapsed() >= QUICK.most * 2 {
            run.with_steps(|steps| steps.read(&setup(Some(8)), Instant::now()));
        }
        async { Ok(session(State::Starting, None, None)) }
    };
    assert_eq!(thread_of(&start, &run, QUICK, read).await, Err(NOT_STARTED.to_string()));
    // The setup ran for twice the patience: the start waited for it. A slow runner's looks make the end vary, so
    // only the setup's end bounds it.
    assert!(
        began.elapsed() >= QUICK.most * 2,
        "it did not give up while the setup ran"
    );
}

#[test]
fn a_start_is_known_by_its_gateway_session_until_its_thread_arrives() {
    let start = start(Via::Nexus);
    assert_eq!((start.thread(), start.machine_session()), (None, None), "nothing yet");
    start.run.with(|state| state.session = Some("cs_1".into()));
    assert_eq!(
        start.machine_session().as_deref(),
        Some("cs_1"),
        "its machine carries Gateway's session id"
    );
    start.run.with(|state| state.thread = Some("th_1".into()));
    assert_eq!(start.thread().as_deref(), Some("th_1"));
}

/// A start that Nexus closed on, as the next launch has it.
fn reopened(thread: Option<&str>) -> CloudStart {
    let before = start(Via::Nexus);
    before.run.with(|state| {
        state.session = Some("cs_1".into());
        state.machine = Some("cm_1".into());
        state.thread = thread.map(String::from);
    });
    assert!(matches!(before.waiting.push(message("Go on")), Push::Queued));
    CloudStart {
        run: ProjectRun::restored(before.run.saved()),
        waiting: Waiting::restored(before.waiting.saved()),
        ..before
    }
}

fn listed(state: CloudState) -> Vec<CloudView> {
    vec![crate::code::cloud_children::tests::machine("cm_1", "cs_1", state)]
}

/// Gateway's session goes on while Nexus is closed: the start finds it, also when Gateway can't be reached at first.
#[tokio::test]
async fn a_reopened_start_finds_its_session_again() {
    let start = reopened(None);
    assert!(start.run.reconnecting());
    let answers = RefCell::new(VecDeque::from([
        Err(Error::Network("offline".into())),
        Ok(session(State::Starting, None, None)),
    ]));
    let read = || {
        let next = answers.borrow_mut().pop_front();
        async move { next.unwrap_or(Err(Error::NotFound)) }
    };
    let (found, machine, asleep) = reconnect(&start, QUICK, || listed(CloudState::Sleeping), read)
        .await
        .expect("it is there");
    assert_eq!((found.id.as_str(), machine.as_str(), asleep), ("cs_1", "cm_1", true));
    assert_eq!(start.waiting.texts().len(), 1, "its message waits on");
    assert_eq!(ask(&start, &start.run).key, "req-1");
}

/// Its machine or its session is gone: it stops, keeps its messages, and only Start again makes a new session.
#[tokio::test]
async fn a_reopened_start_whose_machine_is_gone_stops() {
    let running = || async { Ok(session(State::Running, Some("t_1"), None)) };
    let gone = || async { Err(Error::NotFound) };
    let ended = || async { Ok(session(State::Failed, None, None)) };
    for ix in 0..4 {
        let start = reopened((ix == 0).then_some("t_1"));
        let stopped = match ix {
            0 => reconnect(&start, QUICK, Vec::new, running).await,
            1 => reconnect(&start, QUICK, || listed(CloudState::Gone), running).await,
            2 => reconnect(&start, QUICK, || listed(CloudState::Ready), gone).await,
            _ => reconnect(&start, QUICK, || listed(CloudState::Ready), ended).await,
        };
        assert_eq!(stopped.err().as_deref(), Some(STOPPED), "case {ix}");
        assert_eq!(words::start_failure(&start, STOPPED), STOPPED);
        assert_eq!(start.waiting.texts().len(), 1);
        assert_eq!(ask(&start, &start.run).key, "req-1-1", "Start again is a new session");
    }
}

/// Nexus closed before Gateway answered: nothing is asked by itself, and Start again asks for the same session.
#[tokio::test]
async fn a_start_gateway_never_answered_stops_and_keeps_its_key() {
    let before = start(Via::Nexus);
    let start = CloudStart {
        run: ProjectRun::restored(before.run.saved()),
        ..before
    };
    let read = || async { panic!("there is no session to read") };
    let stopped = reconnect(&start, QUICK, Vec::new, read).await;
    assert_eq!(stopped.err().as_deref(), Some(STOPPED));
    assert_eq!(ask(&start, &start.run).key, "req-1");
}
