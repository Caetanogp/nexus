//! A comment thread's conversation with Nexus, run by the comments list (`page_comments.rs`) on this computer. A thread
//! talks to one side chat of the page's session (`page_comment_nexus.rs`): the session that opened the page, else one
//! started for the page. The side chat is listed with the session's other side chats. Each comment sent to Nexus goes
//! there named by its id, and its answer is read back from the side chat's log into the thread
//! (`page_comment_answers.rs`). A side chat only reads: a change a comment asks for is queued in the session, as Bring
//! back does, and the version the session writes opens in place. No chat opens, and the window stays on the page.
//! Which side chat each thread talks to is kept in the app's settings, so the threads read back after a restart.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::*;
use nexus_workbench::event::{StoredEvent, ThreadSummary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::page_comment_answers::{self as answers, Answer};
use super::super::page_comment_nexus::{Need, PageSession, Step};
use super::super::page_comment_rules::Comment;
use super::super::runs::Runs;
use super::{Load, PageCommentsRail, RailEvent};
use crate::gateway::Verb;
use crate::model::PageBlock;

/// How often a side chat Nexus works in is read again, while a Nexus window has the focus.
const ANSWER_POLL: Duration = Duration::from_secs(2);
/// How long the list waits for an answer before it says Nexus did not answer.
const ANSWER_WAIT: Duration = Duration::from_secs(15 * 60);
/// How many reads may miss the message before the list says it never reached Nexus.
const MISSES: u32 = 3;
/// How often the page is read for the version a change asked of the session.
const VERSION_POLL: Duration = Duration::from_secs(5);
/// How long the list waits for that version.
const VERSION_WAIT: Duration = Duration::from_secs(30 * 60);

/// What runs Nexus for a page's comments on this computer: the Workspace hands it to the list
/// (`page_comment_agent.rs`).
#[derive(Clone)]
pub(crate) struct LocalAgent {
    /// The page's title, for what Nexus is told.
    pub title: String,
    /// The session the page was opened from in this run, and its commands.
    pub origin: Option<(String, Runs)>,
    /// This computer's commands: for the page's own session, and side chats kept from another run.
    pub here: Option<Runs>,
    /// `wb_thread_create`'s arguments for the page's own session, without its text; None with no project to start it
    /// in.
    pub start: Option<Value>,
}

/// What this computer keeps for one page's threads.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Kept {
    /// The session started for the page, when no session opened it.
    #[serde(default)]
    session: Option<String>,
    /// Each thread's side chat, and the session it forks from.
    #[serde(default)]
    threads: HashMap<String, KeptSide>,
    /// The comments whose change went to the session: each goes once.
    #[serde(default)]
    changed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptSide {
    side: String,
    parent: String,
}

/// The list's Nexus state: what it keeps, the page's session, the threads it reads, and the comment each waits on.
#[derive(Default)]
pub(super) struct Local {
    pub(super) agent: Option<LocalAgent>,
    kept: Kept,
    session: PageSession,
    /// The threads whose side chat is being read, and the comment each waits on.
    watching: HashMap<String, String>,
    /// The threads whose side chat was read back since the list opened.
    read: HashSet<String>,
    /// The page is being read for a newer version.
    version_watch: bool,
}

impl Local {
    /// What this computer keeps for page `page_id`.
    pub(super) fn for_page(page_id: &str) -> Self {
        let kept: Kept = crate::paths::page_comment_sides(page_id)
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        Self {
            session: PageSession::known(kept.session.clone()),
            kept,
            ..Self::default()
        }
    }
}

impl PageCommentsRail {
    /// What runs Nexus on this computer for the page changed: the page opened from a session, or the list got its
    /// commands. Threads kept from an earlier run read back.
    pub(crate) fn set_agent(&mut self, agent: Option<LocalAgent>, cx: &mut Context<Self>) {
        self.local.agent = agent;
        self.read_sides(cx);
    }

    /// Comment `comment` (`text`, as posted) in thread `thread` goes to Nexus: to the thread's side chat, or to a new
    /// one when the thread has none. It waits while Nexus answers an earlier comment of the thread.
    pub(crate) fn ask_nexus(&mut self, thread: String, comment: String, text: String, cx: &mut Context<Self>) {
        let known = self.local.kept.threads.get(&thread).map(|kept| kept.side.clone());
        self.answers.insert(comment.clone(), Answer::Working);
        let step = self.nexus.send(&thread, known, comment, text);
        self.thread_again(cx);
        self.run(step, cx);
    }

    fn comments(&self) -> Option<&[Comment]> {
        match &self.load {
            Load::Ready { comments, .. } => Some(&comments.comments),
            _ => None,
        }
    }

    fn page(&self) -> answers::Page<'_> {
        answers::Page {
            id: &self.page_id,
            title: self
                .local
                .agent
                .as_ref()
                .map_or("Untitled", |agent| agent.title.as_str()),
            version: self.version,
        }
    }

    fn run(&mut self, step: Option<Step>, cx: &mut Context<Self>) {
        match step {
            None => {}
            Some(Step::Open { thread, comment, text }) => self.open_side(thread, comment, text, cx),
            Some(Step::Send {
                thread,
                side,
                comment,
                text,
            }) => self.send_turn(thread, side, comment, text, cx),
        }
    }

    /// The commands for side chats that fork from `parent`: the opening session's, else this computer's.
    fn runs_for(&self, parent: &str) -> Option<Runs> {
        let agent = self.local.agent.as_ref()?;
        match &agent.origin {
            Some((origin, runs)) if origin == parent => Some(runs.clone()),
            _ => agent.here.clone(),
        }
    }

    fn thread_runs(&self, thread: &str) -> Option<Runs> {
        let kept = self.local.kept.threads.get(thread)?;
        self.runs_for(&kept.parent)
    }

    fn save_kept(&self) {
        if let Ok(value) = serde_json::to_value(&self.local.kept) {
            crate::paths::save_page_comment_sides(&self.page_id, value);
        }
    }

    /// Open `thread`'s side chat: on the session that opened the page, else on the page's own session, started for it
    /// the first time.
    fn open_side(&mut self, thread: String, comment: String, text: String, cx: &mut Context<Self>) {
        let Some(agent) = self.local.agent.clone() else {
            return self.not_opened(&thread, comment, "Nexus is not running on this computer.".into(), cx);
        };
        if let Some((parent, _)) = agent.origin {
            return self.fork(thread, comment, text, parent, cx);
        }
        if let Some(parent) = self.local.session.id().map(str::to_string) {
            return self.fork(thread, comment, text, parent, cx);
        }
        match self.local.session.need(thread, comment, text) {
            Need::Start => self.start_session(cx),
            Need::Wait | Need::Ready(_) => {}
        }
    }

    /// No side chat opened for `thread`: its comment and those waiting say why.
    fn not_opened(&mut self, thread: &str, comment: String, why: String, cx: &mut Context<Self>) {
        for waiting in std::iter::once(comment).chain(self.nexus.not_opened(thread)) {
            self.answers.insert(waiting, Answer::Failed(why.clone()));
        }
        self.thread_again(cx);
    }

    /// Start the page's own session, in the project the New session screen would pick. The threads waiting for it
    /// fork their side chats once it starts.
    fn start_session(&mut self, cx: &mut Context<Self>) {
        let agent = self.local.agent.clone();
        let started = agent
            .as_ref()
            .and_then(|agent| Some((agent.here.clone()?, agent.start.clone()?)));
        let Some((runs, mut args)) = started else {
            let why = "Open this page from its session, or add a project, so Nexus has a session to answer in.";
            for (thread, comment, _) in self.local.session.not_started() {
                self.not_opened(&thread, comment, why.into(), cx);
            }
            return;
        };
        args["text"] = json!(answers::session_prompt(&self.page()));
        let created = runs.call("wb_thread_create", args);
        cx.spawn(async move |this, cx| {
            let created = created
                .await
                .unwrap_or_else(|_| Err("The session's start answer was lost.".into()))
                .and_then(|value| serde_json::from_value::<ThreadSummary>(value).map_err(|error| error.to_string()));
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| match created {
                Ok(session) => {
                    this.local.kept.session = Some(session.id.clone());
                    this.save_kept();
                    for (thread, comment, text) in this.local.session.started(session.id.clone()) {
                        this.fork(thread, comment, text, session.id.clone(), cx);
                    }
                }
                Err(error) => {
                    let why = format!("Nexus's session did not start. {error}");
                    for (thread, comment, _) in this.local.session.not_started() {
                        this.not_opened(&thread, comment, why.clone(), cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Open a side chat of `parent` for `thread`, then send it comment `comment`.
    fn fork(&mut self, thread: String, comment: String, text: String, parent: String, cx: &mut Context<Self>) {
        let Some(runs) = self.runs_for(&parent) else {
            return self.not_opened(&thread, comment, "Nexus is not running on this computer.".into(), cx);
        };
        let opened = runs.call("wb_side_chat", json!({ "threadId": parent }));
        cx.spawn(async move |this, cx| {
            let side = opened
                .await
                .unwrap_or_else(|_| Err("The side chat's creation answer was lost.".into()))
                .and_then(|value| serde_json::from_value::<ThreadSummary>(value).map_err(|error| error.to_string()))
                .and_then(|side| {
                    if side.side_chat && side.source_thread_id.as_deref() == Some(parent.as_str()) {
                        Ok(side)
                    } else {
                        Err("Nexus opened a side chat on another session.".into())
                    }
                });
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| match side {
                Ok(side) => {
                    let kept = KeptSide {
                        side: side.id.clone(),
                        parent,
                    };
                    this.local.kept.threads.insert(thread.clone(), kept);
                    this.save_kept();
                    let step = this.nexus.opened(&thread, side.id, comment, text);
                    this.run(Some(step), cx);
                }
                Err(error) => {
                    // The page's own session is gone: the next comment starts another.
                    if this.local.session.id() == Some(parent.as_str()) {
                        this.local.session.forget();
                        this.local.kept.session = None;
                        this.save_kept();
                    }
                    this.not_opened(&thread, comment, format!("No side chat opened. {error}"), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Send comment `comment` (`text`) to `side`, then read the side chat until it answers.
    fn send_turn(&mut self, thread: String, side: String, comment: String, text: String, cx: &mut Context<Self>) {
        let Some(runs) = self.thread_runs(&thread) else {
            self.answers
                .insert(comment, Answer::Failed("Nexus is not running on this computer.".into()));
            return self.next_in(&thread, cx);
        };
        let quote = self.thread(&thread).and_then(|thread| thread.root.quote.clone());
        let prompt = answers::prompt(&self.page(), &comment, &text, quote.as_deref());
        let sent = runs.call(
            "wb_send_files",
            json!({ "threadId": side, "text": prompt, "images": [], "files": [] }),
        );
        cx.spawn(async move |this, cx| {
            let sent = sent
                .await
                .unwrap_or_else(|_| Err("The message's answer was lost.".into()));
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| match sent {
                Ok(_) => this.watch(thread, side, comment, cx),
                Err(error) => {
                    this.answers.insert(comment, Answer::Failed(error));
                    this.next_in(&thread, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Read `side` again and again, paced, until its answer to `comment` is in, or [`ANSWER_WAIT`] passes, or the
    /// message never reached it. Then the thread's next comment goes.
    fn watch(&mut self, thread: String, side: String, comment: String, cx: &mut Context<Self>) {
        if self.local.watching.contains_key(&thread) {
            return;
        }
        self.local.watching.insert(thread.clone(), comment);
        let give_up = Instant::now() + ANSWER_WAIT;
        cx.spawn(async move |this, cx| {
            let mut misses = 0;
            let why = loop {
                if Instant::now() >= give_up {
                    break Some("Nexus did not answer in time.");
                }
                cx.background_executor()
                    .timer(crate::wakeups::pace(ANSWER_POLL, cx))
                    .await;
                let Ok(Some(read)) = this.update(cx, |this, _| {
                    this.thread_runs(&thread)
                        .map(|runs| runs.call("wb_thread_events", json!({ "threadId": side, "afterSeq": 0 })))
                }) else {
                    break Some("Nexus is not running on this computer.");
                };
                let events = read
                    .await
                    .unwrap_or_else(|_| Err("The side chat read was lost.".into()))
                    .and_then(|value| {
                        serde_json::from_value::<Vec<StoredEvent>>(value).map_err(|error| error.to_string())
                    });
                let events = match events {
                    Ok(events) => events,
                    Err(error) => {
                        log::info!("page comments: side chat {side} did not read: {error}");
                        continue;
                    }
                };
                // Fails only when the list closed meanwhile.
                let Ok(state) = this.update(cx, |this, cx| this.read_side(&thread, events, cx)) else {
                    return;
                };
                match state {
                    Waited::Answered => break None,
                    Waited::Working => misses = 0,
                    Waited::Missing => {
                        misses += 1;
                        if misses >= MISSES {
                            break Some("Your message did not reach Nexus.");
                        }
                    }
                }
            };
            this.update(cx, |this, cx| {
                if let Some(comment) = this.local.watching.remove(&thread)
                    && let Some(why) = why
                {
                    this.answers.insert(comment, Answer::Failed(why.into()));
                }
                this.next_in(&thread, cx);
            })
            .ok();
        })
        .detach();
    }

    /// `thread`'s side chat read as `events`: each answer goes under the comment it answers, and a change it says
    /// the comment asks for goes to the session. Where the comment the thread waits on stands.
    fn read_side(&mut self, thread: &str, events: Vec<StoredEvent>, cx: &mut Context<Self>) -> Waited {
        let blocks = crate::code::blocks_at(events.into_iter().map(|stored| (stored.seq, stored.at, stored.event)));
        let found = answers::side_answers(&blocks);
        let waited = self.local.watching.get(thread).cloned();
        let mut state = Waited::Missing;
        for side_answer in found {
            let answers::SideAnswer {
                comment,
                answer,
                change,
            } = side_answer;
            let answer = match answer {
                Answer::Answered(text) if change => Answer::Answered(self.queue_change(thread, &comment, text, cx)),
                answer => answer,
            };
            if waited.as_deref() == Some(comment.as_str()) {
                state = if answer == Answer::Working {
                    Waited::Working
                } else {
                    Waited::Answered
                };
            }
            self.answers.insert(comment, answer);
        }
        self.thread_again(cx);
        state
    }

    /// Comment `comment` asks for a change, which the side chat's `answer` says: it goes to the session the side chat
    /// forks from, once, queued behind its running turn. What the thread shows.
    fn queue_change(&mut self, thread: &str, comment: &str, answer: String, cx: &mut Context<Self>) -> String {
        let shown = format!("{answer}\n\n{}", answers::CHANGE_SENT);
        if self.local.kept.changed.iter().any(|sent| sent == comment) {
            return shown;
        }
        let Some(parent) = self.local.kept.threads.get(thread).map(|kept| kept.parent.clone()) else {
            return answer;
        };
        let Some(runs) = self.runs_for(&parent) else {
            return answer;
        };
        let body = self
            .comments()
            .and_then(|comments| comments.iter().find(|c| c.id == comment))
            .map(|c| c.body.clone())
            .unwrap_or_default();
        let request = answers::change_request(&self.page(), &body, &answer);
        self.local.kept.changed.push(comment.to_string());
        self.save_kept();
        let sent = runs.call(
            "wb_send_files",
            json!({ "threadId": parent, "text": request, "images": [], "files": [], "queued": true }),
        );
        let (thread, comment) = (thread.to_string(), comment.to_string());
        cx.spawn(async move |this, cx| {
            let sent = sent
                .await
                .unwrap_or_else(|_| Err("The session's answer was lost.".into()));
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| match sent {
                Ok(_) => this.watch_version(cx),
                Err(error) => {
                    log::info!(
                        "page comments: the change for {comment} in {thread} did not reach the session: {error}"
                    );
                    if let Some(Answer::Answered(text)) = this.answers.get_mut(&comment) {
                        *text = text.replace(
                            answers::CHANGE_SENT,
                            &format!("The change did not reach the session. {error}"),
                        );
                    }
                    this.local.kept.changed.retain(|sent| sent != &comment);
                    this.save_kept();
                    this.thread_again(cx);
                }
            })
            .ok();
        })
        .detach();
        shown
    }

    /// Read the page, paced, until the session wrote a version newer than the one shown: it opens in place.
    fn watch_version(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.local.version_watch, true) {
            return;
        }
        let gateway = self.gateway.clone();
        let path = nexus_client::library::page(&self.page_id);
        let give_up = Instant::now() + VERSION_WAIT;
        cx.spawn(async move |this, cx| {
            while Instant::now() < give_up {
                cx.background_executor()
                    .timer(crate::wakeups::pace(VERSION_POLL, cx))
                    .await;
                let Ok(page) = gateway.request_typed(Verb::Get, path.clone(), None).await else {
                    continue;
                };
                // Fails only when the list closed meanwhile.
                let Ok(newer) = this.update(cx, |this, _| newer_version(&this.page_id, this.version, &page)) else {
                    return;
                };
                if let Some(page) = newer {
                    this.update(cx, |_, cx| cx.emit(RailEvent::Wrote(page))).ok();
                    break;
                }
            }
            this.update(cx, |this, _| this.local.version_watch = false).ok();
        })
        .detach();
    }

    fn next_in(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.thread_again(cx);
        let step = self.nexus.done(thread);
        self.run(step, cx);
    }

    /// Read back each kept side chat of a thread the list shows: its answers show under the comments they answer, and
    /// a message still open is waited for. Each once per list, once the comments and the commands are in.
    pub(super) fn read_sides(&mut self, cx: &mut Context<Self>) {
        let Some(comments) = self.comments() else {
            return;
        };
        let shown: HashSet<&str> = comments.iter().map(answers::thread_of).collect();
        let unread: Vec<(String, KeptSide)> = self
            .local
            .kept
            .threads
            .iter()
            .filter(|(thread, _)| shown.contains(thread.as_str()) && !self.local.read.contains(*thread))
            .map(|(thread, kept)| (thread.clone(), kept.clone()))
            .collect();
        for (thread, kept) in unread {
            let Some(runs) = self.runs_for(&kept.parent) else {
                continue;
            };
            self.local.read.insert(thread.clone());
            let read = runs.call("wb_thread_events", json!({ "threadId": kept.side, "afterSeq": 0 }));
            cx.spawn(async move |this, cx| {
                let events = read
                    .await
                    .unwrap_or_else(|_| Err("The side chat read was lost.".into()))
                    .and_then(|value| {
                        serde_json::from_value::<Vec<StoredEvent>>(value).map_err(|error| error.to_string())
                    });
                // Fails only when the list closed meanwhile.
                this.update(cx, |this, cx| match events {
                    Ok(events) => this.read_back(thread, kept.side, events, cx),
                    // A side chat deleted, or in another store: its thread keeps what Gateway sent.
                    Err(error) => log::info!("page comments: side chat {} did not read: {error}", kept.side),
                })
                .ok();
            })
            .detach();
        }
    }

    /// `thread`'s side chat `side` read back as `events`. A message still open is waited for.
    fn read_back(&mut self, thread: String, side: String, events: Vec<StoredEvent>, cx: &mut Context<Self>) {
        self.read_side(&thread, events, cx);
        let open = self
            .answers
            .iter()
            .filter(|(_, answer)| **answer == Answer::Working)
            .map(|(comment, _)| comment.clone())
            .find(|comment| {
                self.comments().is_some_and(|comments| {
                    comments
                        .iter()
                        .any(|c| c.id == *comment && answers::thread_of(c) == thread)
                })
            });
        if let Some(comment) = open
            && !self.nexus.busy(&thread)
        {
            self.nexus.working(&thread, side.clone());
            self.watch(thread, side, comment, cx);
        }
    }
}

/// Where the comment a thread waits on stands in its side chat.
enum Waited {
    Answered,
    Working,
    Missing,
}

/// The page `page_id` as `GET /v1/pages/{id}` read it, when its latest version is newer than `shown`.
fn newer_version(page_id: &str, shown: Option<u32>, page: &Value) -> Option<PageBlock> {
    let latest = page.get("latestVersion").and_then(Value::as_u64)? as u32;
    shown.is_none_or(|shown| latest > shown).then(|| PageBlock {
        page_id: page_id.to_string(),
        version: latest,
        title: crate::model::text(page, "title")
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Untitled".into()),
        format: crate::model::text(page, "format").unwrap_or_default(),
    })
}
