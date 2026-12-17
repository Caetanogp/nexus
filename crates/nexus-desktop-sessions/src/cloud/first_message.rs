//! A new cloud session's first message with images or files, which the app starts the session's thread with itself
//! (#1482). Gateway's start carries the prompt as text only, so without this the agent got two messages: the prompt,
//! which started its first turn, then the attachments alone.
//!
//! A start with attachments names a creation id ([`creation_id`]). When Gateway's answer names the id it keeps
//! (`appCreationId`), Gateway waits for the app: once the machine's workspace is ready, the app starts the thread with
//! that id, the prompt and the attachments together ([`start_thread`]). Gateway's own start of the thread uses the
//! same id, so it answers the app's thread. An answer without the id (an older Gateway) means Gateway starts the
//! thread itself, and the app sends the attachments after it, as before.
//!
//! The app never assumes its start won: when Gateway's wait ran out first, the thread already had the prompt alone.
//! So it reads the thread's first message ([`carried`]) before it drops the attachments from what it still sends.
//!
//! A call that fails goes again ([`retried`]). The app replaces an outdated host just as the setup ends, so a call
//! made then finds no connection for a few seconds. Starting the thread again is safe: with the same creation id,
//! `wb_thread_create_once` answers the thread it already made.

use std::future::Future;
use std::time::{Duration, Instant};

use nexus_cloud::desktop::sessions::Target;
use nexus_workbench::event::{StoredEvent, WbEvent};
use serde_json::{Value, json};

use super::waiting::Message;
use super::{CloudStart, Machines};
use crate::attachments::Draft;

/// How often the app reads the machine's setup while it waits for the workspace, and how long it waits before it
/// makes a failed call again.
#[cfg(not(test))]
const LOOK: Duration = Duration::from_secs(1);
#[cfg(test)]
const LOOK: Duration = Duration::from_millis(5);

/// How long the app waits for the workspace. Past it, Gateway starts the thread itself.
const SETUP_MOST: Duration = Duration::from_secs(600);

/// How long the app tries to start the thread once the workspace is ready. Gateway waits for the app as long, then
/// starts the thread with the prompt alone, so a later try cannot win.
const HANDOFF_MOST: Duration = Duration::from_secs(60);

/// How long the app tries to read the thread's first message before it counts it as unknown.
const READ_MOST: Duration = Duration::from_secs(20);

/// What a failed try leads to.
#[derive(Debug, PartialEq, Eq)]
enum Try {
    /// Try again: a call failed, or the setup still runs.
    Again(String),
    /// Trying again cannot help: the setup failed, or the answer makes no sense.
    Stop(String),
}

/// Runs `attempt` until it answers, it stops, the person ends the start (`ended`), or `most` passes. A failed try
/// waits [`LOOK`] and goes again: the host may be restarting, or the connection may be coming back.
async fn retried<T, F, Fut>(most: Duration, ended: impl Fn() -> bool, mut attempt: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, Try>>,
{
    let since = Instant::now();
    loop {
        if ended() {
            return Err(super::ENDED.into());
        }
        match attempt().await {
            Ok(answer) => return Ok(answer),
            Err(Try::Stop(reason)) => return Err(reason),
            Err(Try::Again(reason)) if since.elapsed() >= most => return Err(reason),
            Err(Try::Again(_)) => tokio::time::sleep(LOOK).await,
        }
    }
}

/// A start's creation id: a new UUID when it has attachments to send with its first message, else None.
pub(super) fn creation_id(attachments: &Draft) -> Option<String> {
    (!attachments.is_empty()).then(|| uuid::Uuid::new_v4().to_string())
}

/// Starts session `session`'s thread on machine `machine` with creation id `creation`: its first message is `prompt`
/// with the start's images and files. It waits for the machine's workspace first, as Gateway does.
pub(super) async fn start_thread(
    machines: &Machines,
    machine: &str,
    start: &CloudStart,
    target: &Target,
    prompt: &str,
    (session, creation): (&str, &str),
) -> Result<(), String> {
    let project = project_on(machines, machine, target, start).await?;
    let thread = nexus_workbench::creation_thread_id(creation)?;
    let ids = Ids {
        session,
        creation,
        project: &project,
        thread: &thread,
    };
    retried(
        HANDOFF_MOST,
        || start.waiting.ended(),
        || async { create(machines, machine, start, prompt, &ids).await.map_err(Try::Again) },
    )
    .await
}

/// The ids one try of [`start_thread`] names.
struct Ids<'a> {
    session: &'a str,
    creation: &'a str,
    project: &'a str,
    thread: &'a str,
}

/// One try of [`start_thread`] once the workspace is ready: uploads the files, then starts the thread.
async fn create(
    machines: &Machines,
    machine: &str,
    start: &CloudStart,
    prompt: &str,
    ids: &Ids<'_>,
) -> Result<(), String> {
    let new = &start.new;
    let files = machines.upload(machine, ids.thread, &new.attachments).await?;
    let args = json!({
        "requestId": ids.creation,
        "projectId": ids.project,
        "agent": new.agent.as_str(),
        "model": new.model,
        "permissionMode": new.permission_mode,
        "effort": new.effort.map(|effort| effort.as_str()),
        "via": new.via.as_str(),
        "text": prompt,
        "images": crate::attachments::session_images(&new.attachments),
        "files": files,
        "worktree": null,
        "orchestration": null,
        "name": null,
        // As Gateway's own start: the host runs the agent in the session, with its fence.
        "cloudSession": ids.session,
    });
    call(machines, machine, "wb_thread_create_once", args).await.map(drop)
}

/// Whether thread `thread` has `message`, which was on its way when Nexus closed. A read that fails counts as not: a
/// message sent twice is better than a lost one.
pub(super) async fn arrived(machines: &Machines, machine: &str, thread: &str, message: &Message) -> bool {
    let events = call(
        machines,
        machine,
        "wb_thread_events",
        json!({ "threadId": thread, "afterSeq": 0 }),
    )
    .await;
    events
        .ok()
        .and_then(|events| serde_json::from_value::<Vec<StoredEvent>>(events).ok())
        .is_some_and(|events| arrived_in(&events, &message.text))
}

/// [`arrived`] from the thread's events, after its first message. The host adds the files' paths after the text.
fn arrived_in(events: &[StoredEvent], text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && events
            .iter()
            .filter_map(|stored| match &stored.event {
                WbEvent::User { text, .. } => Some(text),
                _ => None,
            })
            .skip(1)
            .any(|sent| sent.trim_start().starts_with(text))
}

/// The project the session starts in on the machine: the empty workspace for a plain start, else the repository's,
/// once the machine's setup is ready. Only a failed setup stops the wait: a failed read goes again.
async fn project_on(machines: &Machines, machine: &str, target: &Target, start: &CloudStart) -> Result<String, String> {
    let ended = || start.waiting.ended();
    if *target == Target::Plain {
        let project = retried(HANDOFF_MOST, ended, || async {
            call(machines, machine, "wb_project_default", json!({}))
                .await
                .map_err(Try::Again)
        })
        .await?;
        return project_id(&project).ok_or_else(|| "The machine has no empty workspace.".into());
    }
    retried(SETUP_MOST, ended, || async {
        let setup = call(machines, machine, "wb_cloud_setup", json!({}))
            .await
            .map_err(Try::Again)?;
        setup_try(setup_project(&setup))
    })
    .await
}

/// A setup read as a try: ready answers, failed stops, and anything else goes again.
fn setup_try(setup: Setup) -> Result<String, Try> {
    match setup {
        Setup::Ready(project) => Ok(project),
        Setup::Failed(reason) => Err(Try::Stop(reason)),
        Setup::Waits => Err(Try::Again("The machine's setup did not finish.".into())),
    }
}

/// Where the machine's setup stands, from `wb_cloud_setup`.
#[derive(Debug, PartialEq, Eq)]
enum Setup {
    Ready(String),
    Failed(String),
    Waits,
}

fn setup_project(setup: &Value) -> Setup {
    match setup["state"].as_str() {
        Some("ready") => match setup.get("project").and_then(project_id) {
            Some(project) => Setup::Ready(project),
            None => Setup::Failed("The machine set the repository up but has no project for it.".into()),
        },
        Some("failed") => Setup::Failed(
            setup["reason"]
                .as_str()
                .unwrap_or("The machine's setup failed.")
                .to_string(),
        ),
        _ => Setup::Waits,
    }
}

fn project_id(project: &Value) -> Option<String> {
    project["id"].as_str().map(str::to_string)
}

async fn call(machines: &Machines, machine: &str, call: &str, args: Value) -> Result<Value, String> {
    machines
        .call(machine, call, args)
        .await
        .map_err(|_| "The machine's answer was lost.".to_string())?
}

/// Whether thread `thread`'s first message carried the start's attachments, so they need not go again. A failed read
/// goes again for [`READ_MOST`], so one dropped call does not send the images twice. Still unknown counts as not: the
/// attachments then go again, as they did before.
pub(super) async fn carried(
    machines: &Machines,
    machine: &str,
    thread: &str,
    start: &CloudStart,
    prompt: &str,
) -> bool {
    let read = || async {
        let events = call(
            machines,
            machine,
            "wb_thread_events",
            json!({ "threadId": thread, "afterSeq": 0 }),
        )
        .await
        .map_err(Try::Again)?;
        serde_json::from_value::<Vec<StoredEvent>>(events).map_err(|error| Try::Stop(error.to_string()))
    };
    match retried(READ_MOST, || start.waiting.ended(), read).await {
        Ok(events) => carried_in(&events, start.new.attachments.images.len(), prompt),
        Err(error) => {
            eprintln!("nexus-desktop-gpui: could not read the cloud session's first message: {error}");
            false
        }
    }
}

/// [`carried`] from the thread's events: its first message has the start's `images`, or, with files only, more than
/// the bare `prompt` (the host adds the files' paths to the text).
pub(super) fn carried_in(events: &[StoredEvent], images: usize, prompt: &str) -> bool {
    let first = events.iter().find_map(|stored| match &stored.event {
        WbEvent::User { text, images, .. } => Some((text, images.len())),
        _ => None,
    });
    match first {
        Some((_, sent)) if images > 0 => sent == images,
        Some((text, _)) => text.trim() != prompt.trim(),
        None => false,
    }
}

#[cfg(test)]
#[path = "first_message_tests.rs"]
mod tests;
