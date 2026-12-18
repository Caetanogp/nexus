//! A side chat beside a Code session: its own log, composer, approvals and draft. Its core owns the fork and Bring
//! back semantics. The window that shows it is its host (`host.rs`); the app's `workspace/side_chat` holds the
//! window's side.
mod budget;
mod commands;
mod composer;
mod controls;
mod dictation;
mod dock;
mod echo;
mod edit;
mod edit_view;
#[cfg(any(test, feature = "test-support"))]
pub mod fakes;
mod history;
pub mod host;
mod keys;
mod menus;
mod message_composer;
mod model_menu;
pub mod operations;
mod partials;
mod permission;
mod rename;
mod render;
mod replies;
mod replies_view;
mod retention;
mod uploads;
mod voice;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use nexus_desktop_sessions::code::{self, Block};
use nexus_desktop_sessions::runs::Runs;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{StoredEvent, ThreadSummary};
pub use retention::RetainedChat;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

// The app's module paths this code was written against, pointing at the crates that hold them now.
#[rustfmt::skip]
#[allow(unused_imports)]
use nexus_desktop_ui::{external_link, i18n, motion, palette};
use nexus_desktop_agents as agents;
use nexus_desktop_command_tray as command_tray;
use nexus_desktop_gateway as gateway;
use nexus_desktop_models as models;
#[allow(unused_imports)]
use nexus_desktop_models::agent;
#[cfg(test)]
use nexus_desktop_pages as pages;
use nexus_desktop_services as services;
#[allow(unused_imports)]
use nexus_desktop_services::{attachments, model, paths, stream};
use nexus_desktop_ui as ui;

pub enum SideEvent {
    Closed(bool),
    /// A "/" command that opens one of the session's tools (`menus.rs`): the workspace runs it.
    Slash(nexus_desktop_models::slash::Action),
    /// Open the draft's images full size at `index`, in the window's image viewer.
    OpenImages(Vec<crate::attachments::Attachment>, usize),
    /// The composer's message left: the side chat's dictation ends, as the session composer's does on send
    /// (`workspace.rs`).
    EndDictation,
    /// The message editor sent or closed: its dictation ends, keeping what is already in it. The quiet composer's last
    /// words still land.
    EndEditDictation,
    /// Esc in the message editor while it dictates: its dictation stops, keeping its words, and the editor stays open.
    StopEditDictation,
    /// A message's editor opened over the quiet composer: the composer's dictation stops, keeping its words.
    QuietDictation,
}
impl EventEmitter<SideEvent> for SideChat {}

pub struct SideChat {
    retired: bool,
    ready: bool,
    allow_partial_stream: bool,
    draft_revision: u64,
    draft_text: String,
    pending: operations::Pending<operations::Completion>,
    _completion: Option<Task<()>>,
    summary: ThreadSummary,
    parent_title: String,
    menu_open: bool,
    renaming: Option<rename::Renaming>,
    /// When the head's title last changed on screen, for its motion (`motion::retitle`).
    retitled: Option<std::time::Instant>,
    /// A read has landed: a title that changes after it changed on screen, not as the side chat loaded.
    loaded: bool,
    /// The composer menu that is open, if any.
    settings: Option<composer::Section>,
    attach_open: bool,
    permissions_collapsed: bool,
    working_since: Option<std::time::Instant>,
    history: history::History,
    dock_height: crate::ui::floating_dock::DockHeight,
    models: Vec<Model>,
    /// Gateway's models the Nexus agent can't run now: the model menu lists them dim, with the reason.
    unusable: Vec<crate::model::ModelChoice>,
    models_loading: bool,
    /// The model menu's cursor: the row it shows as chosen (`model_menu.rs`). Hovering never moves it.
    model_cursor: usize,
    catalog_problem: Option<String>,
    rewrite: Option<composer::Rewrite>,
    /// The queued message a rewrite just saved: its new words fade in (`motion::fade_in`).
    fresh: Option<i64>,
    /// The queued message under the pointer: its chip opens to its whole text (`dock_pieces::queue_text`).
    hovered_queued: Option<i64>,
    runs: Runs,
    events: Vec<StoredEvent>,
    blocks: Vec<Block>,
    texts: HashMap<usize, Entity<TextViewState>>,
    /// The parent session's file chips (`file_chips.rs`), while this side chat shows beside it: a file its answers
    /// name opens in the Workbench, as in the session.
    files: Option<nexus_desktop_side::file_chips::FileChips>,
    streamed: Option<(String, Entity<TextViewState>)>,
    input: Entity<TextareaState>,
    /// The one-line composer has stacked (`composer_parts::ComposerBody`).
    stacked: std::rc::Rc<std::cell::Cell<bool>>,
    /// The composer's "/" and "@"/"#" menus (`menus.rs`).
    menus: nexus_desktop_composer::slash_menu::SlashState,
    /// The window that shows it (`host.rs`): its mic, the "@" menu's sessions and folder, mention pills, voice's
    /// Gateway. Set by `bind_host`.
    host: Option<std::rc::Rc<dyn host::SideHost>>,
    draft: crate::attachments::Draft,
    /// Messages sent but not yet handed to the core, oldest first (`commands.rs`, `flush_outbox`).
    outbox: std::collections::VecDeque<operations::Outgoing>,
    /// The sent message's files while they go up in pieces (`uploads.rs`).
    uploading: Option<crate::attachments::Draft>,
    /// Sent messages the history shows before a read brings them (`echo.rs`).
    echo: Vec<echo::Echo>,
    /// Wakes the read loop at once: a send landed, or the store moved (`store_changed`).
    wake: Option<futures::channel::mpsc::UnboundedSender<()>>,
    /// Up and Down's walk through what was sent (`keys.rs`).
    recall: Option<crate::models::prompt_history::Walk>,
    /// Files are dragged over the window, and a drop attaches them here (`Workspace::show_file_drag`).
    file_drag: bool,
    /// The used-up budget's line for this side chat's payer (`budget.rs`).
    budget: Option<String>,
    /// A send held for the budget, and whether it was queued: it goes once the budget lifts.
    held: Option<bool>,
    /// Stacked replies to passages of side answers (`replies.rs`).
    replies: replies::Replies,
    /// Rewind's confirmation under a message, and a message rewritten in place (`edit.rs`).
    rewinding: Option<edit::Rewinding>,
    editing: Option<edit::Editing>,
    answers: Vec<Entity<InputState>>,
    request: Option<String>,
    permission_reason: Entity<InputState>,
    remember_open: bool,
    permission_scroll: ScrollHandle,
    secret: Entity<InputState>,
    secret_id: Option<String>,
    sending: bool,
    deleting: bool,
    problem: Option<String>,
    note: Option<String>,
    brought_back: bool,
    scroll: history::HistoryList,
    /// The row of the message being edited: the rows after it are what Send replaces, and dim (`edit.rs`).
    edited_row: Option<usize>,
    poll: Option<Task<()>>,
    partial_poll: Option<Task<()>>,
    partial_epoch: u64,
    partial_revision: Option<(String, u64)>,
    /// Its voice call (`voice.rs`).
    voice: voice::SideVoice,
    _subscriptions: Vec<Subscription>,
}

impl SideChat {
    pub fn new(
        summary: ThreadSummary,
        parent_title: String,
        runs: Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask about this session…")
                .submit_on_enter(true)
                .auto_grow(1, 6)
        });
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Paste the secret…")
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if this.retired {
                return;
            }
            match event {
                // Enter sends into the running turn, Ctrl+Enter (Cmd+Enter) queues it for after.
                // While a queued message is rewritten in the composer, Enter saves the rewrite (`composer.rs`).
                InputEvent::PressEnter { shift: false, .. } if this.rewrite.is_some() => this.save_rewrite(window, cx),
                InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } => this.send(*secondary, window, cx),
                InputEvent::Change => {
                    let text = this.input.read(cx).value().to_string();
                    if text != this.draft_text {
                        this.draft_text = text;
                        this.draft_revision = this.draft_revision.wrapping_add(1);
                    }
                }
                _ => {}
            }
        });
        let (replies, mut subscriptions) = replies::Replies::new(window, cx);
        subscriptions.push(subscription);
        let mut chat = Self {
            retired: false,
            ready: true,
            allow_partial_stream: true,
            draft_revision: 0,
            draft_text: String::new(),
            pending: Default::default(),
            _completion: None,
            settings: None,
            attach_open: false,
            permissions_collapsed: false,
            working_since: None,
            history: Default::default(),
            dock_height: Default::default(),
            models: vec![],
            unusable: vec![],
            models_loading: false,
            model_cursor: 0,
            catalog_problem: None,
            rewrite: None,
            fresh: None,
            hovered_queued: None,
            summary,
            parent_title,
            menu_open: false,
            renaming: None,
            retitled: None,
            loaded: false,
            runs,
            events: vec![],
            blocks: vec![],
            texts: HashMap::new(),
            files: None,
            streamed: None,
            input,
            stacked: Default::default(),
            menus: Default::default(),
            host: None,
            draft: Default::default(),
            outbox: Default::default(),
            uploading: None,
            echo: vec![],
            wake: None,
            recall: None,
            file_drag: false,
            budget: None,
            held: None,
            replies,
            rewinding: None,
            editing: None,
            answers: vec![],
            request: None,
            permission_reason: cx.new(|cx| InputState::new(window, cx).placeholder("Reason (optional)")),
            remember_open: false,
            permission_scroll: ScrollHandle::new(),
            secret,
            secret_id: None,
            sending: false,
            deleting: false,
            problem: None,
            note: None,
            brought_back: false,
            scroll: Default::default(),
            edited_row: None,
            poll: None,
            partial_poll: None,
            partial_epoch: 0,
            partial_revision: None,
            voice: Default::default(),
            _subscriptions: subscriptions,
        };
        chat.watch_commands(window, cx);
        chat
    }

    pub fn active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.retired || !self.pending.valid() || !active {
            self.poll = None;
            self.suspend_partials();
            // A voice call ends when its side chat stops showing (`voice.rs`).
            self.end_voice(cx);
            return;
        }
        if self.poll.is_some() {
            return;
        }
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        self.wake = Some(wake);
        self.poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let reads = this.update(cx, |this, _| {
                    if this.retired || !this.pending.valid() {
                        return None;
                    }
                    let id = &this.summary.id;
                    let after = this.events.last().map_or(0, |e| e.seq);
                    // The sessions straight from the store (`wb_threads`), not `wb_overview`: the overview waits for
                    // every agent's model discovery, which can outlast the call's time limit on every read.
                    Some((
                        this.runs
                            .call("wb_thread_events", json!({"threadId":id,"afterSeq":after})),
                        this.runs.call("wb_threads", json!({})),
                    ))
                });
                let Ok(Some((events, threads))) = reads else {
                    break;
                };
                let result = async {
                    let events = events.await.map_err(|_| "The side chat read was lost.".to_string())??;
                    let events: Vec<StoredEvent> = serde_json::from_value(events).map_err(|e| e.to_string())?;
                    let threads = threads
                        .await
                        .map_err(|_| "The side chat state was lost.".to_string())??;
                    let summaries: Vec<ThreadSummary> = serde_json::from_value(threads).map_err(|e| e.to_string())?;
                    Ok::<_, String>((events, summaries))
                }
                .await;
                if this
                    .update_in(cx, |this, window, cx| {
                        if this.retired || !this.pending.valid() {
                            return;
                        }
                        match result {
                            Ok((events, summaries)) => this.apply_read(events, summaries, window, cx),
                            Err(error) => {
                                this.suspend_partials();
                                this.ready = false;
                                this.problem = Some(error);
                            }
                        }
                        this.preserve_gone_rewrite(window, cx);
                        this.follow_secret(window, cx);
                        this.sync_stream(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                // The next read in two seconds, or at once when a send lands or the store moves (`wake`).
                let mut timer = std::pin::pin!(cx.background_executor().timer(Duration::from_secs(2)));
                if let futures::future::Either::Right((None, _)) =
                    futures::future::select(timer.as_mut(), futures::StreamExt::next(&mut woken)).await
                {
                    timer.await;
                }
                // A burst of wakes is one read: the read about to go sees everything they announced.
                while woken.try_recv().is_ok() {}
            }
        }));
    }

    fn apply_read(
        &mut self,
        events: Vec<StoredEvent>,
        summaries: Vec<ThreadSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(parent) = summaries
            .iter()
            .find(|s| Some(s.id.as_str()) == self.summary.source_thread_id.as_deref())
        {
            self.parent_title = parent.title.clone();
        }
        let Some(summary) = summaries.into_iter().find(|s| s.id == self.summary.id) else {
            cx.emit(SideEvent::Closed(true));
            return;
        };
        if !summary.side_chat
            || summary.source_thread_id != self.summary.source_thread_id
            || events.iter().any(|event| event.thread_id != self.summary.id)
        {
            self.ready = false;
            self.problem = Some("The side chat source changed. Reopen it from its parent session.".into());
            return;
        }
        self.ready = true;
        let shown = self.shown_title();
        if summary.updated_at >= self.summary.updated_at {
            self.summary = summary;
        }
        if !events.is_empty() {
            if self.allow_partial_stream {
                crate::stream::settle(
                    &self.runs.source().draft_store(),
                    &self.summary.id,
                    events.iter().map(|stored| &stored.event),
                );
            }
            if !self.allow_partial_stream
                && events.iter().any(|event| {
                    matches!(
                        &event.event,
                        nexus_workbench::event::WbEvent::Text { parent: None, .. }
                            | nexus_workbench::event::WbEvent::TurnEnd { .. }
                            | nexus_workbench::event::WbEvent::Session { .. }
                            | nexus_workbench::event::WbEvent::Error { .. }
                    )
                })
            {
                self.streamed = None;
            }
            if events.iter().any(|stored| {
                stored.at >= self.summary.created_at
                    && matches!(
                        &stored.event,
                        nexus_workbench::event::WbEvent::Text { parent: None, .. }
                    )
            }) {
                self.brought_back = false;
            }
            let after = self.events.last().map_or(0, |event| event.seq);
            self.events.extend(events.into_iter().filter(|event| event.seq > after));
            self.blocks = own_blocks(&self.events, self.summary.created_at);
            self.history
                .versions
                .set_groups(own_versions(&self.events, self.summary.created_at));
            let placeholder = if self.is_empty() {
                "Ask about this session…"
            } else {
                "Ask a follow-up…"
            };
            self.input
                .update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
            for (ix, block) in self.blocks.iter().enumerate() {
                if let Block::Text(text) = block {
                    match self.texts.get(&ix) {
                        Some(view) => view.update(cx, |view, cx| view.set_text(text, cx)),
                        None => {
                            self.texts.insert(ix, cx.new(|cx| TextViewState::markdown(text, cx)));
                        }
                    }
                }
            }
            self.follow_request(window, cx);
            // A spoken turn hears the end of the side agent's turn (`voice.rs`).
            self.follow_voice(cx);
        }
        if self.loaded && self.shown_title() != shown {
            self.retitled = Some(std::time::Instant::now());
        }
        self.loaded = true;

        self.preserve_gone_rewrite(window, cx);
        self.follow_secret(window, cx);
        self.start_partials(window, cx);
        self.echo_read();
        // A restored side chat waits for its first read before its line moves on.
        self.flush_outbox(window, cx);
    }

    fn follow_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = code::pending_approval(&self.blocks);
        let id = pending.and_then(|b| match b {
            Block::Approval { request_id, .. } => Some(request_id.clone()),
            _ => None,
        });
        if self.request == id {
            return;
        }
        self.request = id;
        self.remember_open = false;
        self.permissions_collapsed = false;
        self.permission_reason
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.answers.clear();
        if let Some(Block::Approval { input, .. }) = pending {
            for question in crate::models::agent_questions::questions_of(input) {
                let input = cx.new(|cx| {
                    let mut field = InputState::new(window, cx).placeholder("Your answer");
                    field.set_masked(question.secret, window, cx);
                    field
                });
                self.answers.push(input);
            }
        }
    }

    fn follow_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match &self.runs {
            Runs::Here(r) => r.secret_request(&self.summary.id).map(|s| s.id),
            Runs::There(_) => None,
        };
        if id != self.secret_id {
            self.secret_id = id;
            self.secret.update(cx, |field, cx| field.set_value("", window, cx));
        }
    }

    /// Files dropped or picked: they attach to the message being edited, which is then the one place to type, or else
    /// to the composer.
    pub fn attach_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let files = paths.iter().map(|p| crate::attachments::from_path(p)).collect();
        if self.editing.is_some() {
            nexus_desktop_composer::message_editor::attach(self, files, edit::edit_attachments, cx);
        } else {
            self.attach_files(files, cx);
        }
    }

    fn attach_files(&mut self, files: Vec<crate::attachments::Incoming>, cx: &mut Context<Self>) {
        // A message in flight has left the composer: files attach for the next one meanwhile.
        if self.retired || !self.pending.valid() {
            return;
        }
        let work = cx.background_spawn(async move { crate::attachments::prepare(files) });
        cx.spawn(async move |this, cx| {
            let prepared = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.retired || !this.pending.valid() {
                    return;
                }
                this.problem = crate::attachments::merge(&mut this.draft, prepared);
                this.draft_revision = this.draft_revision.wrapping_add(1);
                cx.notify();
            });
        })
        .detach();
    }

    /// The store moved: a pushed event landed, as the session's view reads it at once. Read now rather than at the
    /// next two-second read, so tool rows, approvals and the final answer show as soon as the session's do.
    pub fn store_changed(&self) {
        if let Some(wake) = &self.wake
            && let Err(error) = wake.unbounded_send(())
        {
            log::debug!("the side chat's read loop has ended: {error}");
        }
    }

    pub fn sync_stream(&mut self, cx: &mut Context<Self>) {
        if self.retired || !self.pending.valid() || !self.ready || !self.allow_partial_stream {
            return;
        }
        let store = self.runs.source().draft_store();
        if self.set_stream(crate::stream::text(&store, &self.summary.id), cx) {
            cx.notify();
        }
    }

    /// Keep the Markdown parser and measured blocks while a partial answer grows. A spoken turn hears it as it grows.
    fn set_stream(&mut self, text: Option<String>, cx: &mut Context<Self>) -> bool {
        let changed = self.take_stream(text, cx);
        if changed {
            self.follow_voice(cx);
        }
        changed
    }

    fn take_stream(&mut self, text: Option<String>, cx: &mut Context<Self>) -> bool {
        match (text, &mut self.streamed) {
            (Some(text), Some((old, view))) if *old != text => {
                view.update(cx, |state, cx| state.set_text(&text, cx));
                *old = text;
                true
            }
            (Some(text), None) => {
                let view = cx.new(|cx| TextViewState::markdown(&text, cx));
                self.streamed = Some((text, view));
                true
            }
            (None, Some(_)) => {
                self.streamed = None;
                true
            }
            _ => false,
        }
    }

    fn answer(&mut self, decision: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Block::Approval {
            request_id,
            tool,
            input,
            ..
        }) = code::pending_approval(&self.blocks)
        else {
            return;
        };
        let mut args = json!({"threadId":self.summary.id,"requestId":request_id,"decision":decision});
        if tool == crate::models::agent_questions::QUESTION_TOOL && decision == "allow" {
            let questions = crate::models::agent_questions::questions_of(input);
            let values: Vec<_> = self
                .answers
                .iter()
                .zip(&questions)
                .map(|(v, q)| {
                    let text = v.read(cx).value().to_string();
                    if q.multi {
                        text.split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    } else {
                        vec![text]
                    }
                })
                .collect();
            if values.iter().any(|v| v.is_empty() || v[0].trim().is_empty()) {
                self.problem = Some("Answer each question before sending.".into());
                cx.notify();
                return;
            }
            args["answers"] = Value::Object(crate::models::agent_questions::question_answers(&questions, &values));
        }
        self.command("wb_approve", args, false, None, window, cx);
    }
}

/// The side panel shows its own conversation; copied parent history only informs the agent.
fn own_blocks(events: &[StoredEvent], since: i64) -> Vec<Block> {
    code::blocks_at(
        events
            .iter()
            .filter(|s| s.at >= since)
            .map(|s| (s.seq, s.at, s.event.clone())),
    )
}

/// Which of the side thread's own messages are versions of one edited message (`code::versions`), as `own_blocks`
/// reads them.
fn own_versions(events: &[StoredEvent], since: i64) -> Vec<Vec<i64>> {
    code::versions::message_versions(events.iter().filter(|s| s.at >= since).map(|s| (s.seq, &s.event)))
}

/// What the window reads and sets on a side chat it shows.
impl SideChat {
    /// The thread's summary as last read.
    pub fn summary(&self) -> &ThreadSummary {
        &self.summary
    }

    /// The composer's field.
    pub fn input(&self) -> &Entity<TextareaState> {
        &self.input
    }

    /// The parent session's file chips, while the side chat shows beside it.
    pub fn set_files(&mut self, files: Option<nexus_desktop_side::file_chips::FileChips>) {
        self.files = files;
    }
}

/// What the app's window tests read and set inside a side chat (`workspace/side_chat/window_tests.rs`).
#[cfg(feature = "test-support")]
impl SideChat {
    pub fn test_ready(&self) -> (bool, bool) {
        (self.ready, self.allow_partial_stream)
    }
    pub fn test_draft(&self) -> &crate::attachments::Draft {
        &self.draft
    }
    pub fn test_draft_mut(&mut self) -> &mut crate::attachments::Draft {
        &mut self.draft
    }
    pub fn test_open_rows(&self) -> &HashSet<String> {
        &self.history.open
    }
    pub fn test_open_rows_mut(&mut self) -> &mut HashSet<String> {
        &mut self.history.open
    }
    pub fn test_set_blocks(&mut self, blocks: Vec<Block>) {
        self.blocks = blocks;
    }
    pub fn test_has_files(&self) -> bool {
        self.files.is_some()
    }
    pub fn test_editor(&self) -> Option<Entity<TextareaState>> {
        self.editing.as_ref().map(|editing| editing.input.clone())
    }
}

/// Recognize only complete command names; /sideways is an agent message.
pub fn side_question(prompt: &str) -> Option<&str> {
    let (command, rest) = prompt.split_once(char::is_whitespace).unwrap_or((prompt, ""));
    matches!(command, "/btw" | "/side").then(|| rest.trim())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod lifecycle_tests;
