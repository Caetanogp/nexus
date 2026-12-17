//! A new cloud session that Gateway starts (`workspace/cloud_default.rs`): Gateway starts it with `POST /v1/sessions`,
//! from a Gateway project, from one repository, or from neither (an empty workspace), on a machine of its own, and (for
//! a project) with the project's setup. The app then follows that machine as any of its cloud machines: it waits until
//! the relay reaches it, waits for the session Gateway made there, and sends the messages that waited meanwhile.
//!
//! A refused start (any answer but a session, offline too) is said in the person's words and goes back to New session
//! on this computer with the message kept: there is no queue for later.
//!
//! A start saved before Nexus closed goes on from the session it already has (`reconnect`): it never asks Gateway for
//! another one, so a restart alone never makes a machine.
//!
//! Once the relay reaches the machine, the start sends it the read-only copy of this computer's notes, as a repository
//! start does (`send_memory`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nexus_cloud::Error;
use nexus_cloud::desktop::sessions::{CloudSession, SessionStart, Target};
use nexus_desktop_core::settings::Settings;
use nexus_workbench::event::Via;
use serde::{Deserialize, Serialize};

use super::start_steps::{self, Steps, beside};
use super::waiting::{Message, Waiting};
use super::{
    Cloud, CloudStart, CloudState, ENDED, Machines, STUCK, StartClock, running, send, send_each, send_memory,
    send_waiting, words,
};
use crate::attachments::Draft;
use crate::machines::CloudView;

/// How a start waits for the session on its machine: it asks Gateway every `look`, for at most `most` once the relay
/// reaches the machine. The time while the host says that it gets the code or runs the setup does not count: a setup
/// can take longer than `most`, and the host ends it by its own limit.
#[derive(Debug, Clone, Copy)]
pub(super) struct Patience {
    pub look: Duration,
    pub most: Duration,
}

impl Patience {
    pub const START: Patience = Patience {
        look: Duration::from_secs(1),
        most: Duration::from_secs(300),
    };
}

/// Why a start that waited [`Patience::most`] failed.
pub const NOT_STARTED: &str = "The machine did not start the session within 5 minutes.";

/// Why a start that Nexus closed on can't go on: its machine is gone, or Gateway never answered it.
pub const STOPPED: &str = "This start stopped when Nexus closed.";

/// What a start with files and nothing typed says: Gateway's start refuses a blank prompt.
const FILES_PROMPT: &str = "See the attached files.";

/// What a start with neither text nor files says: Gateway's start refuses a blank prompt.
const EMPTY_PROMPT: &str = "Start the session.";

/// The run a cloud start waits on: its project, the repository it starts from, or neither, and what its start learned.
/// The copies of a start share it.
#[derive(Debug, Clone)]
pub struct ProjectRun {
    /// What Gateway starts: a project, one repository, or neither.
    target: Target,
    state: Arc<Mutex<RunState>>,
    /// Bumped when Gateway's session ended, so Try again starts a new one.
    attempt: Arc<AtomicU32>,
}

#[derive(Debug, Default)]
struct RunState {
    /// Gateway's session, `cs_…`, once it answered.
    session: Option<String>,
    /// Its machine, `cm_…`, once known: the sidebar places it in the project by this.
    machine: Option<String>,
    /// The session on its machine, once the host started it.
    thread: Option<String>,
    /// Why Gateway refused the start, in the person's words.
    refused: Option<String>,
    /// The start's files as its first message, made once per session: Try again does not send them again, and a
    /// session Gateway started after the last one ended gets them.
    files: Option<Waiting>,
    /// It was saved before Nexus closed, and its machine is not reached again yet.
    reconnecting: bool,
    /// What the start does and has done, for its row.
    steps: Steps,
}

/// A run as a saved start keeps it ([`ProjectRun::saved`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedRun {
    project: Option<String>,
    repo: Option<String>,
    session: Option<String>,
    machine: Option<String>,
    thread: Option<String>,
    attempt: u32,
    /// The start's files went: they do not go again.
    files_sent: bool,
}

impl ProjectRun {
    /// A run Gateway starts from project `id`.
    pub fn new(id: impl Into<String>) -> ProjectRun {
        ProjectRun::of(Target::Project(id.into()))
    }

    /// A run Gateway starts from repository `repo` (`owner/name`) alone: no project, and no setup of one.
    pub fn repo(repo: impl Into<String>) -> ProjectRun {
        ProjectRun::of(Target::Repo(repo.into()))
    }

    /// A run Gateway starts with no repository and no project: an empty workspace.
    pub fn plain() -> ProjectRun {
        ProjectRun::of(Target::Plain)
    }

    fn of(target: Target) -> ProjectRun {
        ProjectRun {
            target,
            state: Arc::default(),
            attempt: Arc::default(),
        }
    }

    /// What the next launch needs to go on with it.
    pub fn saved(&self) -> SavedRun {
        let (project, repo) = match &self.target {
            Target::Project(id) => (Some(id.clone()), None),
            Target::Repo(repo) => (None, Some(repo.clone())),
            Target::Plain => (None, None),
        };
        self.with(|state| SavedRun {
            project,
            repo,
            session: state.session.clone(),
            machine: state.machine.clone(),
            thread: state.thread.clone(),
            attempt: self.attempt.load(Ordering::SeqCst),
            files_sent: state
                .files
                .as_ref()
                .is_some_and(|files| files.saved().messages.is_empty()),
        })
    }

    /// The run of a start that Nexus closed on. Its next [`start`] reconnects.
    pub fn restored(saved: SavedRun) -> ProjectRun {
        let run = ProjectRun::of(match (saved.project, saved.repo) {
            (Some(id), _) => Target::Project(id),
            (None, Some(repo)) => Target::Repo(repo),
            (None, None) => Target::Plain,
        });
        run.attempt.store(saved.attempt, Ordering::SeqCst);
        run.with(|state| {
            state.session = saved.session;
            state.machine = saved.machine;
            state.thread = saved.thread;
            state.files = saved.files_sent.then(|| {
                let sent = Waiting::default();
                sent.close_empty();
                sent
            });
            state.reconnecting = true;
        });
        run
    }

    /// Whether it goes on after a restart, and its machine is not reached again yet.
    pub fn reconnecting(&self) -> bool {
        self.with(|state| state.reconnecting)
    }

    /// The Gateway project it starts in, when it starts in one.
    pub fn project_id(&self) -> Option<&str> {
        match &self.target {
            Target::Project(id) => Some(id),
            Target::Repo(_) | Target::Plain => None,
        }
    }

    fn with<T>(&self, read: impl FnOnce(&mut RunState) -> T) -> T {
        read(&mut self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    pub(super) fn with_steps<T>(&self, read: impl FnOnce(&mut Steps) -> T) -> T {
        self.with(|state| read(&mut state.steps))
    }

    /// Gateway's session, once it answered: its machine's `sessionId`.
    pub fn session(&self) -> Option<String> {
        self.with(|state| state.session.clone())
    }

    /// This run once Gateway answered it with session `session`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answered(self, session: &str) -> ProjectRun {
        self.with(|state| state.session = Some(session.into()));
        self
    }

    /// Its machine, once known.
    pub fn machine(&self) -> Option<String> {
        self.with(|state| state.machine.clone())
    }

    /// The session on its machine, once the host started it.
    pub fn thread(&self) -> Option<String> {
        self.with(|state| state.thread.clone())
    }

    /// Why Gateway refused the start. Read once: Try again starts clean.
    pub fn take_refused(&self) -> Option<String> {
        self.with(|state| state.refused.take())
    }

    /// Gateway ended the session: Try again starts a new one, and that one gets the start's files again. The ended
    /// session's thread goes, so a message typed while the new one starts waits for its thread instead of going to the
    /// one that is gone. Gateway's session and its machine stay until the next start names new ones: End names the
    /// start by them until then (`CloudStart::is_session`).
    fn next_session(&self, waiting: &Waiting) {
        self.attempt.fetch_add(1, Ordering::SeqCst);
        self.with(|state| {
            state.thread = None;
            state.files = None;
        });
        waiting.reopen();
    }

    /// The start's files as its first message, queued once for this session: Try again sends them only if they did
    /// not go.
    fn files(&self, attachments: &Draft) -> Waiting {
        self.with(|state| {
            state
                .files
                .get_or_insert_with(|| {
                    let files = Waiting::default();
                    if let Some(message) = first_message(attachments) {
                        let _ = files.push(message);
                    }
                    files
                })
                .clone()
        })
    }

    /// The start's idempotency key: the same on a retry, a new one after Gateway's session ended.
    fn key(&self, request_id: &str) -> String {
        match self.attempt.load(Ordering::SeqCst) {
            0 => request_id.to_string(),
            attempt => format!("{request_id}-{attempt}"),
        }
    }
}

/// Who pays, as the model chip says: the person's own plan, else Nexus credits.
pub fn payer(via: Via) -> &'static str {
    match via {
        Via::Subscription => "plan",
        Via::Nexus => "nexus",
    }
}

/// The start as Gateway reads it.
pub fn ask(start: &CloudStart, run: &ProjectRun) -> SessionStart {
    SessionStart {
        target: run.target.clone(),
        agent: start.new.agent.as_str().to_string(),
        model: start.new.model.clone(),
        permission_mode: start.new.permission_mode.clone(),
        effort: start.new.effort,
        prompt: first_prompt(&start.new.text, &start.new.attachments),
        title: words::session_title(&start.new.text),
        key: run.key(&start.request_id),
        payer: payer(start.new.via),
        app_creation_id: super::first_message::creation_id(&start.new.attachments),
        account: start.account.clone(),
    }
}

/// Gateway's start carries the text and refuses a blank prompt: a start with no text says what it has.
fn first_prompt(text: &str, attachments: &Draft) -> String {
    let text = text.trim();
    if !text.is_empty() {
        return text.to_string();
    }
    if attachments.is_empty() {
        EMPTY_PROMPT.into()
    } else {
        FILES_PROMPT.into()
    }
}

/// Starts `start` in its run (see the module): answers the session's id on its machine.
pub async fn start(
    machines: &Machines,
    cloud: &Cloud,
    settings: &(dyn Fn() -> Settings + Sync),
    start: &CloudStart,
) -> Result<String, String> {
    let made = start_run(machines, cloud, settings, start).await;
    // However it ended: a try after this one asks Gateway.
    start.run.with(|state| state.reconnecting = false);
    made
}

async fn start_run(
    machines: &Machines,
    cloud: &Cloud,
    settings: &(dyn Fn() -> Settings + Sync),
    start: &CloudStart,
) -> Result<String, String> {
    let run = &start.run;
    // The person ended it before Gateway made anything: no session, no machine, and nothing sent.
    if start.waiting.ended() {
        return Err(ENDED.into());
    }
    let mut clock = StartClock::new();
    run.with_steps(|steps| steps.begin(&crate::paths::cloud_start_times(), Instant::now()));
    let reconnecting = run.reconnecting();
    let (session, machine, failed) = if reconnecting {
        let reached = reconnect(
            start,
            RECONNECT,
            || machines.cloud(),
            || async {
                let session = cloud.gateway_session(&run.session().ok_or(Error::NotFound)?).await?;
                cloud.sync().await.map_err(Error::Network)?;
                Ok(session)
            },
        );
        let (session, machine, asleep) = clock.step("reconnect", reached.await)?;
        run.with(|state| state.machine = Some(machine.clone()));
        if asleep {
            // The session was made and nothing waits for it: its machine sleeps on.
            if let Some(thread) = &session.thread_id
                && run.files(&start.new.attachments).close_empty()
                && start.waiting.close_empty()
            {
                cloud.remember_thread(&machine, thread);
                return Ok(thread.clone());
            }
            cloud.wake(&machine)?;
        }
        machines.sync(&settings());
        (session, machine, None)
    } else {
        let started = match clock.step_gateway("create", cloud.start_session(&ask(start, run)).await, |error| {
            error.code()
        }) {
            Ok(started) => started,
            Err(error) => return Err(refuse(run, refusal(&error))),
        };
        run.with(|state| state.session = Some(started.session.id.clone()));
        if started.session.ended() {
            clock.failed("ended", None);
            run.next_session(&start.waiting);
            return Err(ended_line(started.session.error));
        }
        let machine = match started.machine {
            Some(machine) => machine.machine.id,
            None => clock.step("machine", machine_of(machines, cloud, &started.session.id).await)?,
        };
        run.with(|state| state.machine = Some(machine.clone()));
        machines.sync(&settings());
        // Try again after a failed step: the machine resumes from it, and that step's error no longer counts.
        let failed = cloud.progress(&machine).filter(|step| step.error.is_some());
        if failed.is_some() {
            cloud.retry(&machine)?;
        }
        (started.session, machine, failed)
    };
    // A start that went on after a restart or a failed step: its times are not a whole start's.
    let resumed = reconnecting || failed.is_some();
    let comes_up = beside(
        running(machines, &machine, failed, &start.waiting),
        start_steps::watch_machine(machines, &machine, run),
    );
    clock.step("running", comes_up.await)?;
    run.with(|state| state.reconnecting = false);
    run.with_steps(|steps| steps.nexus_ready(Instant::now()));
    // Gateway may have started the agent already: its `recall` reads the copy once it lands.
    send_memory(cloud, &machine, start).await;
    // Codex on the ChatGPT plan signs in on its new machine first, with the code the start card shows: the first
    // message waits for it (`codex_sign_in`). A machine that keeps its sign-in answers at once.
    if nexus_workbench::cloud_agent::signs_in_on_machine(start.new.agent, start.new.via) {
        let waiting = start.waiting.clone();
        let ended = move || waiting.ended();
        clock.step("codex", cloud.codex_sign_in(&machine, &ended).await)?;
    }
    // Gateway waits for the app's first message, with its attachments: the app starts the thread itself.
    let prompt = first_prompt(&start.new.text, &start.new.attachments);
    let creation = session.app_creation_id.as_deref();
    if let (Some(creation), None) = (creation, &session.thread_id)
        && let Err(error) = beside(
            super::first_message::start_thread(
                machines,
                &machine,
                start,
                &run.target,
                &prompt,
                (&session.id, creation),
            ),
            start_steps::watch_host(machines, &machine, run),
        )
        .await
    {
        // Gateway starts the thread with the prompt alone once its wait ends; the attachments go after it.
        eprintln!("nexus-desktop-gpui: the cloud session's first message goes without its attachments: {error}");
    }
    let thread = match session.thread_id.clone() {
        Some(thread) => {
            clock.lap("session");
            thread
        }
        None => clock.step(
            "session",
            beside(
                thread_of(start, run, Patience::START, || cloud.gateway_session(&session.id)),
                start_steps::watch_host(machines, &machine, run),
            )
            .await,
        )?,
    };
    run.with(|state| state.thread = Some(thread.clone()));
    // The machine keeps the thread id too: a session opened by it is still found while the machine sleeps, before its
    // threads are read.
    cloud.remember_thread(&machine, &thread);
    let files = run.files(&start.new.attachments);
    if creation.is_some() && super::first_message::carried(machines, &machine, &thread, start, &prompt).await {
        // They went with the first message: nothing is left to send of them.
        let _ = files.next();
    }
    if let Some(message) = start.waiting.take_unsure()
        && super::first_message::arrived(machines, &machine, &thread, &message).await
    {
        start.waiting.take_back(message.id);
    }
    let sent = async {
        send_first(machines, &machine, &thread, &files).await?;
        send_waiting(machines, &machine, &thread, &start.waiting).await
    };
    clock.step("message", sent.await)?;
    clock.report();
    // One that went on from a failed step says nothing about a whole start.
    if !resumed {
        crate::paths::save_cloud_start_times(&start_steps::with_time(
            crate::paths::cloud_start_times(),
            clock.total(),
        ));
    }
    Ok(thread)
}

/// The start's files as its session's first message: its text is empty, because Gateway's start carries the text.
/// None when the person attached nothing.
fn first_message(attachments: &Draft) -> Option<Message> {
    if attachments.is_empty() {
        return None;
    }
    Some(Message {
        attachments: attachments.clone(),
        ..Message::default()
    })
}

/// Sends the start's files before the messages that waited: Gateway's start takes the text only. Each goes once, and
/// an answer that was lost is not sent again ([`send_each`]).
async fn send_first(machines: &Machines, machine: &str, id: &str, files: &Waiting) -> Result<(), String> {
    send_each(
        files,
        |message| async move { send(machines, machine, id, &message).await },
    )
    .await
}

/// How a saved start looks for its session again: as often as `look`, for as long as Gateway can't be reached. A
/// session with no machine gets `most` to name one.
const RECONNECT: Patience = Patience {
    look: Duration::from_secs(2),
    most: STUCK,
};

/// Finds the session and the machine of a start that Nexus closed on: Gateway's session, its machine, and whether the
/// machine sleeps. `read` reads the session, then the machines that `list` answers. Fails with [`STOPPED`] when either is gone; the next
/// start is then a new one.
async fn reconnect<F, Fut>(
    start: &CloudStart,
    patience: Patience,
    list: impl Fn() -> Vec<CloudView>,
    mut read: F,
) -> Result<(CloudSession, String, bool), String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<CloudSession, Error>>,
{
    let run = &start.run;
    if run.session().is_none() {
        // Gateway never answered: Start again asks with the same key, so a session it did make is that one.
        return Err(STOPPED.into());
    }
    let stopped = || {
        run.next_session(&start.waiting);
        Err(STOPPED.into())
    };
    let mut unnamed: Option<Instant> = None;
    loop {
        if start.waiting.ended() {
            return Err(ENDED.into());
        }
        match read().await {
            Ok(session) if session.ended() => return stopped(),
            Ok(session) => {
                let known = run.machine();
                let machine = list().into_iter().find(|machine| {
                    known.as_deref() == Some(&machine.id) || machine.info.session_id.as_deref() == Some(&session.id)
                });
                match machine {
                    Some(machine) if machine.info.state == CloudState::Gone => return stopped(),
                    Some(machine) => {
                        let asleep = words::is_asleep(&machine.info);
                        return Ok((session, machine.id, asleep));
                    }
                    None if known.is_some() => return stopped(),
                    None if unnamed.get_or_insert_with(Instant::now).elapsed() >= patience.most => return stopped(),
                    None => {}
                }
            }
            Err(Error::NotFound) => return stopped(),
            // Offline, or Gateway is restarting: the session is there once it answers.
            Err(_) => {}
        }
        tokio::time::sleep(patience.look).await;
    }
}

fn refuse(run: &ProjectRun, line: String) -> String {
    run.with(|state| state.refused = Some(line.clone()));
    line
}

/// The machine Gateway made for session `session`, from the list, when its answer named none yet.
async fn machine_of(machines: &Machines, cloud: &Cloud, session: &str) -> Result<String, String> {
    cloud.sync().await?;
    machines
        .cloud()
        .into_iter()
        .find(|machine| machine.info.session_id.as_deref() == Some(session))
        .map(|machine| machine.id)
        .ok_or_else(|| "Nexus started the session but named no machine for it.".to_string())
}

/// Waits until Gateway says the session runs on its machine: answers its id there. Fails when the session ended,
/// when the person ended it, or after [`Patience::most`].
pub(super) async fn thread_of<F, Fut>(
    start: &CloudStart,
    run: &ProjectRun,
    patience: Patience,
    mut read: F,
) -> Result<String, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<CloudSession, Error>>,
{
    let mut since = Instant::now();
    loop {
        if start.waiting.ended() {
            return Err(ENDED.into());
        }
        // A read that fails (a blip) is asked again; the deadline still holds.
        if let Ok(session) = read().await {
            if let Some(thread) = session.thread_id {
                return Ok(thread);
            }
            if session.ended() {
                run.next_session(&start.waiting);
                return Err(ended_line(session.error));
            }
        }
        if run.with_steps(|steps| steps.host_works(Instant::now())) {
            since = Instant::now();
        }
        if since.elapsed() >= patience.most {
            return Err(NOT_STARTED.into());
        }
        tokio::time::sleep(patience.look).await;
    }
}

fn ended_line(error: Option<String>) -> String {
    match error {
        Some(error) => format!("The session ended before it started: {error}"),
        None => "The session ended before it started.".into(),
    }
}

/// What a refused start says ([`words::refusal`]).
pub fn refusal(error: &Error) -> String {
    match error {
        Error::NotFound => "This repository or project is gone, or cloud sessions are off on this Nexus.".into(),
        Error::Network(_) => "Nexus can't be reached, so the session can't start in the cloud.".into(),
        other => words::refused(other),
    }
}

#[cfg(test)]
#[path = "project_start_tests.rs"]
mod tests;
