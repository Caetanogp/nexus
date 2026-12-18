//! A Code session, read from the Nexus app's event log: what the person asked, the agent's text, its thinking and
//! one line per tool call. When this build runs the sessions (`code_run.rs`), the dock under it (`code_dock.rs`) sends
//! to the agent, queues behind a running turn, stops it, and answers what the agent asks: a question, a plan or a
//! request to use a tool. While the Nexus app runs them, the session is read-only here and follows the store, polled.

use super::held_send::{self, Blocker};
use super::pending_sends;
pub(super) use crate::models::code_turns::{EditCall, edit_calls, restored_draft, turn_answer, turn_of};
pub(super) use crate::ui::fold_rows::tool_icon;
use crate::ui::format;
pub(super) use crate::ui::glass::jump_circle;
use crate::ui::short_links::short_links;
use crate::ui::tooltip::Tip as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_code_view::nav::NavView as _;
use nexus_desktop_code_view::rows;
pub(super) use nexus_desktop_composer::message_actions::{MessageAction, action_now, can_act_on};
#[cfg(test)]
pub(super) use nexus_desktop_composer::tool_rows::ask_line;
pub(super) use nexus_desktop_composer::tool_rows::{ask_verb, fix_request, step_row, tool_mark, tool_row};
pub(super) use nexus_desktop_composer::transcript_lines::{error_row, with_copy, working_line};
pub(super) use nexus_desktop_composer::transcript_lines::{notice_row, now_on};
#[cfg(test)]
pub(super) use nexus_desktop_composer::user_message::user_bubble;
pub(super) use nexus_desktop_composer::user_message::{shown_text, user_prompt};
pub(super) use nexus_desktop_sessions::now_line::{
    Now, now_doing, now_line, setup_running, start_words, thought_summary, turn_seed,
};

use gpui_kit::component::input::{InputEvent, TextareaState};
#[cfg(test)]
use nexus_workbench::event::PermissionMode;
use nexus_workbench::event::{Decision, TurnStatus};
use nexus_workbench::queued_delivery::Delivery;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::code_dock::{PLAN_TOOL, QUESTION_TOOL, plan_of};
use super::code_pages::AutoPage;
use super::message_editor;
use super::mic::Field;
use super::minimap::Minimap;
use super::{COPIED_FOR, Place, SettingsSection, View, Workspace, glyph, transcript};
#[cfg(test)]
use crate::code::CodeSession;
use crate::code::{self, AgentRow, Block, Status};
#[cfg(test)]
use crate::code::{MOVED_ON, Transcript};
use crate::code_run::NewSession;
use crate::motion;
use crate::pages::PageId;
use crate::palette::Palette;

/// How often the working line's elapsed time moves.
pub(super) const WORKING_TICK: Duration = Duration::from_secs(1);

/// How near the top, in blocks, the reader scrolls before the page before loads (`timeline-view.tsx` counts pixels).
const OLDER_MARGIN: usize = 10;

/// How much a message a rewind took back, and what answered an earlier version, fade.
const REWOUND_OPACITY: f32 = 0.5;

pub(super) use nexus_desktop_code_view::state::{Editing, Pending, RestoreStep, Restoring, Rewinding};

pub(in crate::workspace) use nexus_desktop_code_view::implement::implement_elsewhere;
#[cfg(test)]
pub(in crate::workspace) use nexus_desktop_code_view::implement::implement_title;
pub(in crate::workspace) use nexus_desktop_code_view::prompt_stops::{
    focused_minimap_preview, focused_minimap_rows, minimap_preview, minimap_rows,
};
use nexus_desktop_code_view::transcript_parts::{
    render_agent_end, render_receipt, render_restore_confirm, render_rewind_confirm, render_waiting_receipt,
};
#[cfg(test)]
use nexus_desktop_code_view::view::retain_texts;
pub(in crate::workspace) use nexus_desktop_code_view::view::{CodeView, transcript_list};

/// A view of session `id`. Its list scrolls the window's cite toolbar, and catches the jump button up at the end.
pub(in crate::workspace) fn new_code_view(id: String, window: &mut Window, cx: &mut Context<Workspace>) -> CodeView {
    let list = transcript_list();
    list.set_scroll_handler(cx.listener(|this, event: &ListScrollEvent, window, cx| {
        // Back at the end, nothing is new.
        if event.is_following_tail
            && let View::Code(view) = &mut this.view
        {
            view.scrollback.caught_up();
        }
        this.cite_scrolled(window, cx)
    }));
    CodeView::new(
        id,
        list,
        super::session_start::StartCard::new(cx),
        super::action_card::ActionCard::new(cx),
        super::cite_selection::CiteState::new(cx.focus_handle(), window.viewport_size()),
        super::code_dock::new_dock(window, cx),
    )
}

/// A new draft view's id: no other one of this launch has it.
pub(in crate::workspace) fn draft_id() -> String {
    static DRAFTS: AtomicU64 = AtomicU64::new(0);
    format!("draft-{}", DRAFTS.fetch_add(1, Ordering::Relaxed))
}

/// The view of a session not made yet, under a draft id, with its first message showing.
pub(in crate::workspace) fn pending_code_view(
    new: NewSession,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> CodeView {
    let mut view = new_code_view(draft_id(), window, cx);
    view.pending = Some(Pending {
        images: std::sync::Arc::new(crate::code_media::tool_images(crate::attachments::session_images(
            &new.attachments,
        ))),
        new,
        failed: None,
        moved_from: None,
        cloud: None,
    });
    view.working_since = Some(Instant::now());
    // A new session: every page it writes is new.
    view.auto_page = AutoPage::new(true);
    view
}

impl Workspace {
    /// Whether the open Code session's agent is working now: the composer shows Stop, and Esc stops it.
    pub(super) fn code_running(&self) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        self.runner.is_some()
            && self
                .projects
                .iter()
                .flat_map(|project| &project.sessions)
                .any(|session| session.id == view.id && session.status == Status::Running)
    }

    /// Whether the open session has a message on its way that starts the now line: sent, its turn not begun
    /// (`pending_sends.rs`).
    pub(super) fn sending_here(&self, view: &CodeView) -> bool {
        pending_sends::in_transcript(self.cloud_delivering(&view.id), self.code_running())
            && self.cloud_ui.outgoing.waiting(&view.id).next().is_some()
    }

    /// The open session's clock starts with a send that draws in its transcript, as the now line's.
    /// What the now line says while a message is on its way: the step the workbench said it waits on, until the log
    /// shows it.
    fn sending_words(&self, view: &CodeView) -> String {
        let unlogged = !self.cloud_ui.outgoing.unseen(&view.id, &view.blocks).is_empty();
        pending_sends::words(self.cloud_ui.outgoing.step_of(&view.id).filter(|_| unlogged))
    }

    pub(super) fn start_send_clock(&mut self) {
        let shows = matches!(&self.view, View::Code(view)
            if pending_sends::in_transcript(self.cloud_delivering(&view.id), self.code_running()));
        if shows && let View::Code(view) = &mut self.view {
            view.working_since.get_or_insert_with(Instant::now);
        }
    }

    /// The messages sent into the running turn that the agent has not read yet, oldest first: they wait on the
    /// composer, "On queue", and join the transcript where the agent reads them. Only Claude Code and Codex say when
    /// they read a message, so a Nexus agent's stay in the transcript, as does a message a stopped session never read.
    pub(super) fn sent_on_queue(&self) -> &[nexus_workbench::queued_delivery::Message] {
        let View::Code(view) = &self.view else {
            return &[];
        };
        // A coding agent's session confirms; Nexus's own agent is no coding agent.
        let confirms = self
            .code_session()
            .is_some_and(|session| session.agent.coding().is_some());
        if confirms && self.code_running() {
            &view.queue.sending
        } else {
            &[]
        }
    }

    /// Message `seq` waits on the composer ([`Self::sent_on_queue`]), not in the transcript.
    fn waits_on_composer(&self, seq: i64) -> bool {
        self.sent_on_queue().iter().any(|message| message.seq == seq)
    }

    /// Send the composer's text to the open Code session, or start a new one with it. `queued`: while the session's turn
    /// runs, the message waits for it to end (a chip in the dock) instead of joining it.
    pub(super) fn submit_code(&mut self, prompt: String, queued: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_local()
            && matches!(self.view, View::NewCode)
            && let Some(id) = self.code_form.provider.clone()
            && let Some(runner) = self.runner.as_ref()
            && self.local_code_blocker().is_none()
            && !self.start_blocked(cx)
        {
            let source = runner.source_guard();
            let signed_out = self.gateway.signed_out_guard();
            let agent = self.code_form.agent;
            let project = self.code_form.project.clone();
            let model = self.code_form.model.clone();
            let text = self.composer.text.read(cx).value();
            let prepared = self.compose_code_prompt(&prompt);
            let attachment_ids: Vec<_> = self.draft.all().map(|item| item.id).collect();
            let server_model = self.code_form.selected_server_model().map(str::to_owned);
            let validation = crate::pages::local_providers::validate_for_launch(
                id.clone(),
                agent,
                server_model.clone(),
                move || source() && signed_out(),
                cx,
            );
            self.code_form.provider_validation = Some(cx.spawn_in(window, async move |this, cx| {
                let result = validation.await;
                if let Err(error) = this.update_in(cx, |this, window, cx| {
                    this.code_form.provider_validation = None;
                    this.sync_draft(window, cx);
                    if this.is_local()
                        && matches!(this.view, View::NewCode)
                        && this.code_form.provider.as_ref() == Some(&id)
                        && this.code_form.agent == agent
                        && this.code_form.project == project
                        && this.code_form.model == model
                        && this.code_form.selected_server_model() == server_model.as_deref()
                        && this.composer.text.read(cx).value() == text
                        && this.compose_code_prompt(&prompt) == prepared
                        && this.draft.all().map(|item| item.id).eq(attachment_ids)
                    {
                        match result {
                            Ok(()) => this.submit_code_checked(prompt, queued, window, cx),
                            Err(error) => {
                                this.code_form.require_provider_reselection(error);
                                this.load_local_provider_choices(cx);
                            }
                        }
                    }
                    cx.notify();
                }) {
                    eprintln!("nexus-desktop-gpui: provider validation closed: {error}");
                }
            }));
            cx.notify();
            return;
        }
        self.submit_code_checked(prompt, queued, window, cx);
    }

    fn compose_code_prompt(&self, text: &str) -> String {
        let prompt = super::stacked_replies::message(self.pending_replies(), text);
        nexus_workbench::diff_comment::prompt_text(self.pending_diff_comments(), &prompt)
    }

    fn submit_code_checked(&mut self, prompt: String, queued: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_code_in(prompt, queued, None, window, cx);
    }

    /// `empty` is this computer's empty workspace, once it is made for a session with no project.
    fn submit_code_in(
        &mut self,
        prompt: String,
        queued: bool,
        empty: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // No project on this computer: the session runs in the empty workspace, made first when missing, whatever
        // project was picked before.
        if matches!(self.view, View::NewCode)
            && self.code_form.plain
            && empty.is_none()
            && !self.cloud_ui.on
            && !self.is_local()
            && let Some(runner) = self.runner.as_ref()
        {
            let made = runner.default_project();
            cx.spawn_in(window, async move |this, cx| {
                let made = made
                    .await
                    .unwrap_or_else(|_| Err("This computer's runner stopped.".into()));
                this.update_in(cx, |this, window, cx| {
                    if !matches!(this.view, View::NewCode) || !this.code_form.plain || this.cloud_ui.on {
                        return;
                    }
                    match made {
                        Ok(project) => this.submit_code_in(prompt, queued, Some(project), window, cx),
                        Err(error) => this.composer.pass_note(error, cx),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        let submitted = self.draft_submission(cx);
        // Stacked replies go first, each passage quoted over its reply, then the composer's text (`stacked_replies.rs`).
        let prompt = self.compose_code_prompt(&prompt);
        if prompt.is_empty() && self.draft.is_empty() {
            return;
        }
        // Signing in, the service still connecting or an attachment still being read: the message waits for it in the
        // composer, and goes once it clears (`held_send.rs`).
        if let Some(blocker @ (Blocker::Service | Blocker::Attaching)) = self.send_blocker(cx) {
            self.hold_send(blocker, queued, cx);
            return;
        }
        // A used-up budget holds the message: its line says why, and it sends once the budget is raised.
        if self.hold_for_limit(cx) {
            cx.notify();
            return;
        }
        // One send of files in pieces at a time in a session, as the Nexus app's composer (`uploads.rs`). A cloud session
        // still starting queues the message behind its first.
        // The message waits for them, and goes once they are sent (`held_send.rs`).
        if self.send_blocker(cx) == Some(Blocker::Uploading) {
            self.hold_send(Blocker::Uploading, queued, cx);
            return;
        }
        // A new message leaves a failed compaction behind.
        if let View::Code(view) = &mut self.view {
            view.compaction.clear();
        }
        if matches!(self.view, View::NewCode) && self.start_blocked(cx) {
            // Plans off hold the message: their setup line says what to do, and it sends once the plan is picked.
            if self.hold_for_plans(cx) {
                cx.notify();
                return;
            }
            // A missing key holds the message: its setup line says what to do, and it sends once the key lands.
            if !self.hold_for_key(cx) {
                let note = self.blocked_send_note(cx);
                self.composer.edit(cx, |composer, _| composer.note = Some(note.into()));
                // The Enter that tried to send is not part of the draft: it leaves the text as it was typed.
                let typed = self.composer.text.read(cx).value().to_string();
                if let Some(kept) = typed.strip_suffix('\n') {
                    let kept = kept.to_string();
                    self.composer
                        .text
                        .update(cx, |state, cx| state.set_value(kept, window, cx));
                }
            }
            cx.notify();
            return;
        }
        self.note_setup_start();
        // A new cloud session starts on a machine of its own (`cloud_view.rs`).
        if matches!(self.view, View::NewCode) && self.cloud_ui.on {
            self.cancel_dictation();
            if self.start_cloud(prompt, window, cx) {
                self.code_state
                    .diff_comments
                    .remove(super::diff_comments::NEW_CODE_DRAFT);
                self.save_diff_comments(cx);
                self.composer.edit(cx, |composer, _| composer.note = None);
                self.composer
                    .text
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.composer.edit(cx, |composer, _| composer.empty = true);
                self.draft_submitted(submitted, window, cx);
            }
            cx.notify();
            return;
        }
        // A cloud session still starting: the message waits behind the first (`cloud_view.rs`).
        if self.starting_cloud().is_some() {
            if self.starting_cloud().is_some_and(|start| start.waiting.is_full()) {
                self.composer.edit(cx, |composer, _| {
                    composer.note = Some(super::cloud_view::waiting_full_note().into())
                });
                cx.notify();
                return;
            }
            self.cancel_dictation();
            if !self.send_while_starting(prompt, queued, cx) {
                cx.notify();
                return;
            }
            if let View::Code(view) = &self.view {
                let id = view.id.clone();
                self.replies_sent(&id);
            }
            self.composer.edit(cx, |composer, _| composer.note = None);
            self.composer
                .text
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = true);
            self.draft_submitted(submitted, window, cx);
            cx.notify();
            return;
        }
        // A server's session or project runs there; this computer's need this build's runner.
        let target = match &self.view {
            View::Code(view) => Some(view.id.clone()),
            View::NewCode => empty.or_else(|| super::run_place::start_project_id(self).map(String::from)),
            _ => None,
        };
        let runs = match &target {
            Some(id) => self.runs(id).is_some(),
            None => self.runner.is_some(),
        };
        if !runs {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        }
        if matches!(self.auth, super::Auth::SignedIn)
            && self.code_session().is_some_and(|session| session.saved_provider)
        {
            self.composer.edit(cx, |composer, _| {
                composer.note = Some("Sign out to continue on this provider".into())
            });
            cx.notify();
            return;
        }
        let new = match &self.view {
            // The message waits for the session to open, and goes then (`held_send.rs`).
            View::Code(view) if view.pending.is_some() => {
                self.hold_send(Blocker::Starting, queued, cx);
                return;
            }
            // No machine routes the session by any id known yet (`session_key.rs`): the message stays in the composer,
            // and the machine wakes so it lists the session.
            View::Code(view) if self.session_key(&view.id).route().is_none() => {
                super::cloud_asleep::wake(self, cx);
                self.composer.edit(cx, |composer, _| {
                    composer.note = Some(super::cloud_view::STILL_OPENING.into())
                });
                cx.notify();
                return;
            }
            View::Code(view) => {
                let after = crate::outgoing::last_logged(view.loaded, &view.blocks);
                if let Some((runs, route)) = self.routed(&view.id) {
                    let id = route.thread().to_string();
                    // To a sleeping cloud machine, the send wakes it and waits: the session shows as working.
                    self.sending_to_cloud(&id, cx);
                    let mut draft = std::mem::take(&mut self.draft);
                    // Referenced artifacts go as a block in the text: the agent reads them with the `nexus` CLI.
                    let prompt = draft.take_artifacts(&prompt, self.gateway.url());
                    let there = matches!(runs, super::runs::Runs::There(_));
                    let send = if there {
                        self.hold_behind(&id, prompt, draft, queued)
                    } else {
                        Some((prompt, draft))
                    };
                    if let Some((prompt, mut draft)) = send {
                        self.begin_upload(&mut draft, &prompt, window, cx);
                        // The message shows at once: in the transcript, with the now line under it, until the session
                        // logs it (`pending_sends.rs`), and leaves when the session answers it, by the id its sends carry
                        // (`outgoing.rs`). While a cloud machine wakes for it, it shows where it was placed now: in the
                        // transcript when it starts the next turn, else on the queue.
                        let message_id = nexus_desktop_sessions::send_once::new_id();
                        let place = self.cloud_ui.outgoing.place_for(&id, self.code_running());
                        let outgoing = &mut self.cloud_ui.outgoing;
                        outgoing.sent(&id, message_id.clone(), prompt.clone(), after, place);
                        self.start_send_clock();
                        runs.send(&route, message_id, prompt, draft, queued);
                    }
                    self.code_state.diff_comments.remove(&id);
                    self.save_diff_comments(cx);
                    self.replies_sent(&id);
                }
                None
            }
            View::NewCode => {
                let Some(project_id) = target else {
                    // The project menu opens as the way on, and the note links to it (`place_links.rs`).
                    self.open_project_menu(window, cx);
                    self.composer.edit(cx, |composer, _| {
                        composer.note = Some(super::place_links::NO_PROJECT.into())
                    });
                    cx.notify();
                    return;
                };
                if self.code_form.review.on && self.code_form.review.number.is_none() {
                    self.composer.edit(cx, |composer, _| {
                        composer.note = Some("Choose the pull request to review, under Review a pull request.".into())
                    });
                    cx.notify();
                    return;
                }
                let mut attachments = std::mem::take(&mut self.draft);
                let prompt = attachments.take_artifacts(&prompt, self.gateway.url());
                self.begin_upload(&mut attachments, &prompt, window, cx);
                Some(self.new_session(project_id, prompt, attachments))
            }
            _ => return,
        };
        self.cancel_dictation();
        if let Some(new) = new {
            self.replace_diff_comments(Vec::new(), cx);
            self.start_pending(new, submitted.as_ref(), window, cx);
        }
        self.upload_view();
        self.composer.edit(cx, |composer, _| composer.note = None);
        self.composer
            .text
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.composer.edit(cx, |composer, _| composer.empty = true);
        self.draft_submitted(submitted, window, cx);
        cx.notify();
    }

    /// Open the session view at once for a new session, its message showing, and have the runner make it.
    pub(super) fn start_pending(
        &mut self,
        new: NewSession,
        submitted: Option<&super::drafts::Submission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runs) = self.runs(&new.project_id) else {
            return;
        };
        self.begin_launch_motion(cx);
        let title = new.text.lines().next().unwrap_or("Code session").to_string();
        let view = crate::workspace::code_view::pending_code_view(new.clone(), window, cx);
        if self.is_local() {
            let provider_start = submitted.filter(|_| new.provider.is_some()).map(|submission| {
                super::local_mode::PendingProviderStart {
                    project: new.project_id.clone(),
                    submission: submission.clone(),
                }
            });
            self.local_mode.starts.insert(view.id.clone(), provider_start);
        }
        self.code_form.starting = Some(view.id.clone());
        // New session's Speed Fast goes to the session once it is made (`runs.rs`).
        let fast = matches!(self.view, View::NewCode) && self.form_fast();
        self.code_form.fast_start = fast.then(|| view.id.clone());
        // Fast is for this session only: the next one starts at Standard.
        self.code_form.fast = false;
        self.hold_section_start(&view.id, Some(&new.project_id));
        // The organization's API for one session: the next one asks again.
        self.code_form.api_once = false;
        runs.create(view.id.clone(), new);
        let launch_motion = self.launch_motion.clone();
        // A voice call whose spoken turn starts the session goes on in it (`session_voice.rs`).
        let voice = self.code_state.voice.set_aside();
        self.reset_chat(cx);
        self.launch_motion = launch_motion;
        self.open_chat.edit_head(cx, |head| head.set_title(title.into()));
        let draft = view.id.clone();
        self.set_view(View::Code(view), cx);
        self.code_state.voice.bring_back(voice, &draft, cx);
        self.scroll.scroll_to_bottom();
    }

    /// Make the session that failed to start again, from the same choices and message.
    pub(super) fn retry_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A cloud session starts again with the same request id: the same machine, from the step that failed. Its
        // line can show a failed step before its start has stopped: then the start goes on as it is.
        let going = matches!(&self.view, View::Code(view) if self.cloud_ui.starts.going(&view.id));
        if self.starting_cloud().is_some() && (going || crate::cloud::get().is_none()) {
            return;
        }
        let cloud = match &mut self.view {
            View::Code(view) => view.pending.as_mut().and_then(|pending| {
                let start = pending.cloud.clone()?;
                pending.failed = None;
                Some((view.id.clone(), start))
            }),
            _ => None,
        };
        if let Some((draft, start)) = cloud {
            if let View::Code(view) = &mut self.view {
                view.working_since = Some(Instant::now());
            }
            self.run_cloud_start(draft, start, window, cx);
            cx.notify();
            return;
        }
        let project = match &self.view {
            View::Code(view) => view.pending.as_ref().map(|pending| pending.new.project_id.clone()),
            _ => None,
        };
        let Some(runs) = project.and_then(|project| self.runs(&project)) else {
            return;
        };
        let local = self.is_local();
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(pending) = &mut view.pending else {
            return;
        };
        if local {
            self.local_mode.starts.insert(view.id.clone(), None);
        }
        pending.failed = None;
        view.working_since = Some(Instant::now());
        self.code_form.starting = Some(view.id.clone());
        runs.create(view.id.clone(), pending.new.clone());
        cx.notify();
    }

    /// Back to New session with the message that failed to start in the composer, to change it. A cloud session's
    /// messages that waited behind it come back too, after it.
    pub(super) fn edit_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A waiting message being rewritten goes back as it was, with the others: the person's draft comes back first.
        self.cancel_queued_edit(window, cx);
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(mut pending) = view.pending.take() else {
            return;
        };
        let draft = view.id.clone();
        self.open_new_code_form(window, cx);
        // A cloud start goes back to New session still meant for its plain project.
        if let Some(started) = self.cloud_ui.starts.take(&draft) {
            self.groups.pending = started.home;
            super::cloud_saved::SavedStarts::sync(self);
        }
        // A start from a section's "+" goes back to New session still meant for that section.
        self.groups.section_pending = self.groups.section_starts.remove(&draft).map(|start| start.section);
        if let Some(start) = &pending.cloud {
            for message in start.waiting.take_all() {
                pending.new.text = [pending.new.text.as_str(), message.text.as_str()]
                    .into_iter()
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                pending.new.attachments.images.extend(message.attachments.images);
                pending.new.attachments.files.extend(message.attachments.files);
            }
            start.waiting.end();
            // Keep any draft the person typed in New session while this start was pending.
            let typed = self.composer.text.read(cx).value().to_string();
            pending.new.text = restored_draft(&typed, &pending.new.text);
            let mut attachments = std::mem::take(&mut self.draft);
            attachments.images.extend(pending.new.attachments.images);
            attachments.files.extend(pending.new.attachments.files);
            attachments.upload = None;
            pending.new.attachments = attachments;
            // Back on Cloud, with the same repository, or none.
            self.cloud_ui.on = true;
            self.code_form.plain = start.repo_url().is_none();
            self.cloud_ui.repo = start.repo_url().map(|repo| crate::cloud::CloudRepo {
                name: repo.to_string(),
                url: repo.to_string(),
                private: false,
                pushed_at: None,
            });
            // A start in a project goes back to it, as the person had it.
            if let Some(project) = start.run.project_id() {
                self.cloud_ui.project = self
                    .gateway_view(cx)
                    .and_then(|view| view.in_project(None, Some(project)));
                self.cloud_ui.run_picked = true;
            }
        } else {
            let project = pending.new.project_id;
            let empty = self
                .projects
                .iter()
                .any(|listed| listed.id == project && listed.empty_workspace);
            if empty {
                self.code_form.plain = true;
            } else {
                self.code_form.plain = false;
                self.code_form.project = Some(project);
            }
        }
        // New session's one draft, which `open_new_code_form` showed: the text goes back into it.
        self.draft = pending.new.attachments;
        let text = pending.new.text;
        self.composer.text.update(cx, |state, cx| {
            state.set_value(super::slash::mention::pills::content(&text), window, cx)
        });
        self.composer
            .edit(cx, |composer, _| composer.empty = text.trim().is_empty());
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// The session was made: the draft view takes its id in place, so nothing reopens.
    pub(super) fn pending_created(&mut self, draft: &str, id: &str, cx: &App) -> bool {
        let View::Code(view) = &mut self.view else {
            return false;
        };
        if !view.is_draft() || view.id != draft {
            return false;
        }
        if let Some(pending) = &view.pending
            && pending.cloud.is_none()
        {
            self.side.prepare_project_ide_handoff(&pending.new.project_id, id);
        }
        view.id = id.to_string();
        // A voice call in the new session follows its id (`session_voice.rs`).
        self.code_state.voice.renamed(draft, id);
        // A session started here: its first output counts, as the Nexus app's launched session.
        view.auto_browser = super::auto_preview::AutoBrowser::new(true);
        view.navigation_fresh = true;
        let moved = view.pending.as_mut().and_then(|pending| pending.moved_from.take());
        if let (Some(moved), Some(runner)) = (moved, &self.runner) {
            for call in moved_on(id, moved) {
                match call {
                    MovedOnCall::Title(args) => runner.update_session(args),
                    MovedOnCall::Stop {
                        thread,
                        request,
                        message,
                    } => runner.approve(thread, request, Decision::Deny, Some(message), None, None),
                }
            }
        }
        self.visit(Place::Code(id.to_string()), cx);
        true
    }

    /// The open cloud session was opened by Gateway's id (`cs_…`), and its own (`t_…`) is known now: the view goes on
    /// under that one, with its draft, and reads its history. Called whenever the machines or Gateway's rows change.
    pub(super) fn settle_open_id(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let (from, to) = (view.id.clone(), self.session_key(&view.id).id().to_string());
        if from == to {
            return;
        }
        if let View::Code(view) = &mut self.view {
            view.id = to.clone();
            view.reading = None;
        }
        self.code_state.voice.renamed(&from, &to);
        self.rename_draft(&from, &to, cx);
        let place = Place::Code(to);
        for kept in &mut self.journal.places {
            if *kept == Place::Code(from.clone()) {
                *kept = place.clone();
            }
        }
        self.remember_place(&place, cx);
        self.read_code_transcript(cx);
    }

    /// The session could not be made: the draft view says why, if it is open.
    pub(super) fn pending_failed(&mut self, draft: &str, error: &str) -> bool {
        let View::Code(view) = &mut self.view else {
            return false;
        };
        if view.id != draft {
            return false;
        }
        let Some(pending) = &mut view.pending else {
            return false;
        };
        pending.failed = Some(error.to_string().into());
        view.working_since = None;
        true
    }

    /// Read the open session's page before the first event shown, once for each first event.
    pub(super) fn read_older_code(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        if !view.more || view.asked_before == view.start {
            return;
        }
        view.asked_before = view.start;
        view.older = true;
        self.read_code_transcript(cx);
    }

    /// Keep the working line's start: set while the session starts or its agent works, cleared once it stops.
    pub(super) fn sync_working(&mut self) {
        self.code_state.working_times.retain(|id| {
            self.projects
                .iter()
                .flat_map(|project| &project.sessions)
                .any(|session| session.id == id && matches!(session.status, Status::Running | Status::NeedsYou))
        });
        let running = self.code_running();
        let delivering = matches!(&self.view, View::Code(view) if self.cloud_delivering(&view.id));
        let sending = matches!(&self.view, View::Code(view) if self.sending_here(view));
        let View::Code(view) = &mut self.view else {
            return;
        };
        let starting = view.pending.as_ref().is_some_and(|pending| pending.failed.is_none());
        if running && !view.is_draft() {
            let previous_turn = view
                .blocks
                .iter()
                .rev()
                .find_map(|block| match block {
                    Block::Turn { seq, .. } => Some(*seq),
                    _ => None,
                })
                .or_else(|| (view.loaded && !view.more).then_some(0));
            view.working_since = Some(self.code_state.working_times.since(
                &view.id,
                previous_turn,
                view.working_since.unwrap_or_else(Instant::now),
                Instant::now(),
            ));
        } else if starting || delivering || sending {
            view.working_since.get_or_insert_with(Instant::now);
        } else {
            view.working_since = None;
        }
    }

    /// Why the Code sessions are read-only here, as text: for a form or a panel. Over the composer, the read-only setup
    /// line says it with its fix (`read_only.rs`).
    pub(super) fn read_only_note(&self) -> SharedString {
        self.owner
            .note()
            .map(SharedString::from)
            .unwrap_or_else(|| "Code sessions open here once you're signed in to an organization.".into())
    }

    pub(super) fn render_code(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        self.render_code_framed(view, None, None, palette, cx)
    }

    /// A Code session's view, with `header` over its transcript and `dock` in place of its own: a sub-agent's view
    /// (`agent_view.rs`) is the session's, with its breadcrumbs and its dock.
    pub(super) fn render_code_framed(
        &self,
        view: &CodeView,
        header: Option<AnyElement>,
        dock: Option<AnyElement>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.code_list.error.is_some()
            && self.code.is_none()
            && !view.is_draft()
            && crate::machines::get().machine_of(&view.id).is_none()
        {
            return self.render_code_store_error(palette, cx).into_any_element();
        }
        let connecting = self.servers.iter().any(|server| {
            matches!(
                server.status,
                nexus_remote::machine::Status::Connecting { .. } | nexus_remote::machine::Status::Updating
            )
        });
        if missing_session(
            self.code_list.loaded && self.code_list.error.is_none(),
            self.session_by_id(&view.id).is_some(),
            view.is_draft(),
            // A cloud session is known by its machine even before its log is read (its machine may sleep).
            connecting || self.machine_coming(view) || self.cloud_machine_of_session(&view.id).is_some(),
        ) {
            let offline = self
                .servers
                .iter()
                .any(|server| !matches!(server.status, nexus_remote::machine::Status::Connected { .. }));
            return v_flex().flex_1().size_full().items_center().justify_center().gap(px(16.))
                .child(div().text_size(px(24.)).text_color(palette.foreground).child("This session isn't here"))
                .child(div().max_w(px(460.)).text_center().text_size(px(14.)).text_color(palette.muted).child(if offline {
                    "A server is offline right now, and this session may be on it. It will show up here once the server is back."
                } else {
                    "It belongs to another organization, it ended when Nexus quit, or it is on a server you removed."
                }))
                .child(div().id("missing-session-new").cursor_pointer().text_size(px(14.)).child("Start a new session")
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_code(window, cx))))
                .into_any_element();
        }
        // Scrolled up from the end: the list stopped following it.
        let away = view.loaded && !view.list.is_following_tail();
        // Near the top of a session with older events: read the page before (`timeline-view.tsx`'s `useOlderPages`).
        if away && view.more && view.asked_before != view.start && view.list.logical_scroll_top().item_ix < OLDER_MARGIN
        {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.read_older_code(cx));
            });
        }
        v_flex()
            .relative()
            // The home leaving under a session just started (`launch_motion.rs`).
            .children(self.render_launch_exit(palette, cx))
            .child(self.code_pane.measure(cx))
            .capture_any_mouse_down(cx.listener(|this, event, window, cx| this.cite_pointer_down(event, window, cx)))
            .capture_any_mouse_up(cx.listener(|this, event, window, cx| this.cite_pointer_up(event, window, cx)))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.cite_pointer_up(event, window, cx)),
            )
            .capture_key_down(cx.listener(|this, event, window, cx| this.cite_key(event, window, cx)))
            .child(self.render_cite(palette, cx))
            // The reply box over a passage, while it is open (`stacked_replies.rs`).
            .children(self.render_reply_box(palette, cx))
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .children(header)
            // The transcript is a cached view of its own (`pane.rs`): a caret blink in the composer leaves it be.
            .child(self.render_transcript_pane(super::pane::Region::CodeTranscript))
            // Reserve the whole dock below the transcript, including workbench notices. It lies on the pane's ground,
            // as the transcript does, and marks the strip over it that the transcript's foot fades in (`foot_fade.rs`).
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w_full()
                    .child(super::foot_fade::mark(super::foot_fade::foot(
                        &crate::frost::Look::now(&palette),
                        self.ide_active(),
                    )))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(self.composer_width()))
                            .mx_auto()
                            .px(px(24.))
                            .pb(px(28.))
                            .child(dock.unwrap_or_else(|| self.render_code_dock(view, palette, cx))),
                    ),
            )
            .when(
                view.dock.permissions.reviewing && !view.dock.permissions.pending(&view.blocks).is_empty(),
                |area| {
                    area.child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(crate::frost::cover(&palette))
                            .p(px(12.))
                            .children(self.render_permission_queue(view, palette, self.code_pane.height() - 24., cx)),
                    )
                },
            )
            .into_any_element()
    }

    /// A session's transcript: its list, the fades under the title and above the dock, the minimap, the find bar and
    /// the jump to the latest. Drawn in its own pane (`pane.rs`).
    pub(super) fn render_code_scroll(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        use super::foot_fade::{Layer, layer};
        // Scrolled up from the end: the list stopped following it.
        let away = view.loaded && !view.list.is_following_tail();
        let foot = super::foot_fade::foot(&crate::frost::Look::now(&palette), self.ide_active());
        let unseen = view.scrollback.unseen();
        // The prompt the visible part answers, once it scrolled up out of view (`code_scrollback.rs`).
        let pinned = super::code_scrollback::pinned_prompt(view);
        let column = self.column_width();
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            // The foot's fade lies under the text and over it (`foot_fade.rs`).
            .child(layer(foot, Layer::Under))
            .child(
                list(
                    view.list.clone(),
                    cx.processor(|this: &mut Self, ix: usize, window, cx| {
                        let palette = Palette::for_choice(this.theme, window.appearance());
                        this.render_code_item(ix, palette, window, cx)
                    }),
                )
                .size_full(),
            )
            .child(transcript::top_fade(palette))
            .child(layer(foot, Layer::Over))
            .when_some(pinned, |area, (ix, line)| {
                let pin = super::code_scrollback::render_pinned(line, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_code(|view| view.go_prompt(ix), cx)));
                area.child(super::code_scrollback::pinned_row(
                    motion::fade_in(pin, "code-pinned-in"),
                    column,
                ))
            })
            .when(view.nav.loading_top(), |area| {
                area.child(super::code_nav::loading_earlier(palette))
            })
            .child(self.render_code_minimap(view, palette, cx))
            .when(view.find.open, |area| {
                area.child(self.render_code_find_bar(view, palette, cx))
            })
            .when_some(motion::presence("code-jump", away, cx), |area, phase| {
                area.child(transcript::over_dock(px(0.), render_jump(unseen, phase, palette, cx)))
            })
            .into_any_element()
    }

    /// The minimap beside the transcript (`minimap.rs`): a tick per message and per answer.
    fn render_code_minimap(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        // In a sub-agent's view, a tick per message from the lead and per run of its answer.
        if view.focus.is_some() {
            let rows = focused_minimap_rows(view);
            let map = Minimap {
                id: "code-minimap",
                list: view.list.clone(),
                rows: rows.clone(),
                end: view.blocks.len(),
                column: self.column_width(),
                state: &view.minimap,
                slot: code_minimap,
            };
            return self.render_minimap(map, &|row| focused_minimap_preview(view, &rows, row), palette, cx);
        }
        let rows = minimap_rows(&view.blocks);
        let map = Minimap {
            id: "code-minimap",
            list: view.list.clone(),
            rows: rows.clone(),
            end: view.blocks.len(),
            column: self.column_width(),
            state: &view.minimap,
            slot: code_minimap,
        };
        self.render_minimap(map, &|row| minimap_preview(&view.blocks, &rows, row), palette, cx)
    }

    /// One item of the transcript's list, in the centered column: a block, or the tail after the last one.
    fn render_code_item(
        &mut self,
        ix: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let View::Code(view) = &mut self.view else {
            return div().into_any_element();
        };
        if let Some(Block::Text(markdown)) = view.blocks.get(ix).map(Block::inner)
            && let Some(text) = view.texts.get_mut(ix)
            && text.is_none()
        {
            let entity = cx.new(|cx| TextViewState::markdown(&short_links(markdown), cx));
            view.cite.observers.insert(
                entity.entity_id(),
                cx.observe_in(&entity, window, |this, _, window, cx| this.refresh_cite(window, cx)),
            );
            *text = Some(entity);
        }
        self.mark_code_text(ix, cx);
        let mut media = self.code_item_media(ix, palette, cx);
        let images = self.code_user_images(ix, palette, cx);
        let View::Code(view) = &self.view else { unreachable!() };
        let entry = view.blocks.get(ix);
        // A folded sub-agent hides all its nested rows, including work-fold headers. In a sub-agent's view, only its part
        // draws.
        let Some(agent_depth) = entry.map_or(Some(0), |block| view.place_in_view(block)) else {
            return div().into_any_element();
        };
        let row_seq = super::code_folds::event_seq(&view.starts, ix);
        let row_id = sync::row_element_id(entry, row_seq, ix);
        // A row of an edited message's version not shown takes no room (`message_versions.rs`).
        let version = view.versions.row(ix);
        if version.hidden {
            return div().id(row_id).w_full().into_any_element();
        }
        // What answered an earlier version shown read-only dims, unless it dims itself already.
        let dim = version.dim
            && !matches!(
                entry.map(Block::inner),
                Some(Block::User { rewound: true, .. } | Block::Turn { reverted: true, .. })
            );
        // The lead's message to the focused sub-agent and its report back, as one agent's words to another.
        if let Some(block) = entry.filter(|block| view.focus_edge(block)) {
            let block = block.inner().clone();
            let width = self.column_width();
            return v_flex()
                .id(row_id)
                .w_full()
                .max_w(px(width))
                .mx_auto()
                .px(px(24.))
                .pt(px(if ix == 0 { 28. } else { 14. }))
                .child(self.render_agent_words(ix, &block, palette, cx))
                .into_any_element();
        }
        let width = self.column_width();
        let make_column = || v_flex().w_full().max_w(px(width)).mx_auto().px(px(24.));
        // Its run's card header and fold row, then its own row unless its card or fold is closed (`code_folds.rs`).
        let place = view.folds.get(ix).cloned().unwrap_or_default();
        let lead = self.fold_lead(&place, palette, cx);
        let View::Code(view) = &self.view else { unreachable!() };
        let lead = (!lead.is_empty()).then(|| make_column().pt(px(if ix == 0 { 28. } else { 14. })).children(lead));
        // A row in a card or fold eases open and closed (`motion::reveal`). Closed at rest it builds nothing, but its
        // area still draws, so it keeps its state and eases open next time. Both the outer row container (`row_id`)
        // and the reveal (`fold_id`) are keyed by event seq so mid-list subagent insertions keep in-flight animations
        // attached to their block and never shift a visible block onto a closed fold's Reveal state.
        let moving = row_seq.and_then(|seq| view.fold_motion(seq));
        let in_fold = place.hidden || place.depth > 0 || moving.is_some();
        let fold_id = match row_seq {
            Some(seq) => ("fold-row", seq as u64),
            None => ("fold-row-syn", ix as u64),
        };
        // Every row of a turn, a closed fold's header row among them, shows the turn's hover footer.
        let turn = turn_of(&view.blocks, ix);
        let track_turn = |row: Stateful<Div>, cx: &mut Context<Self>| {
            row.when_some(turn, |row, seq| {
                row.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if let View::Code(view) = &mut this.view {
                        if *hovered {
                            view.hovered_turn = Some((ix, seq));
                        } else if view.hovered_turn.is_some_and(|(row, _)| row == ix) {
                            view.hovered_turn = None;
                        }
                        cx.notify();
                    }
                }))
            })
        };
        if place.hidden && moving.is_none() {
            // A closed fold draws its header ("Used 7 tools") here, as the lead of its first hidden row.
            return track_turn(div().id(row_id).w_full(), cx)
                .children(lead)
                .child(crate::motion::reveal(fold_id, false, None))
                .into_any_element();
        }
        // A row its card just closed keeps its place on the rail while it folds away.
        let fold_depth = place.depth.max(moving.unwrap_or(0));
        // Under a header the row follows closely; in an open card or fold it sits in.
        let first = ix == 0 && lead.is_none();
        // Steps in an open card stack on its rail with no gap between them.
        let rail = fold_depth > 0;
        let top = px(match (lead.is_some(), first) {
            (true, _) => 4.,
            (false, true) => 28.,
            (false, false) if rail => 0.,
            (false, false) if agent_depth > 0 => 4.,
            (false, false) => 14.,
        });
        let indent = super::code_folds::INDENT;
        let column = if rail {
            // The rail: a 1px line 7 in from the head's chevron, the rows 14 past it (22 with the line, `INDENT`).
            let depth = agent_depth + usize::from(fold_depth) - 1;
            v_flex()
                .ml(px(indent * depth as f32 + 7.))
                .pl(px(14.))
                .border_l_1()
                .border_color(palette.border)
        } else {
            match agent_depth {
                0 => make_column(),
                depth => make_column().pl(px(24. + indent * depth as f32)),
            }
        };
        // A fan-out's `start_session` rows: the first is its compare card, the others fold into it, in place of each
        // attempt's own subsession card (`compare_card.rs`).
        let mut compare = match view.blocks.get(ix).map(Block::inner) {
            Some(Block::Tool { call, error: None, .. }) => super::compare_card::compare_slot(self, call),
            _ => None,
        };
        let item = match view.blocks.get(ix).map(Block::inner) {
            Some(Block::Tool { .. }) if compare.is_some() => match compare.take() {
                Some(super::compare_card::CompareSlot::Card(fan_out)) => column
                    .pt(top)
                    .child(super::compare_card::render_compare_card(&fan_out, palette, cx)),
                _ => return div().into_any_element(),
            },
            Some(Block::Setup(row)) => column
                .pt(px(if first { 28. } else { 14. }))
                .child(self.render_setup_row(ix, row, palette, cx)),
            // Plumbing (the agent loading a tool) takes no row, and no gap.
            Some(Block::Tool { name, .. }) if hidden_tool(name) => return div().into_any_element(),
            Some(Block::Agent(row)) => {
                // The group card sits above the first sub-agent's row.
                let first_agent = !view.blocks[..ix].iter().any(|block| matches!(block, Block::Agent(_)));
                let show_group = first_agent && agent_depth == 0 && crate::canon_preview::transcript_actions();
                column
                    .pt(top)
                    .when(show_group, |column| {
                        column.children(
                            self.render_agent_group(&view.blocks, self.column_width(), palette, cx)
                                .map(|card| div().w_full().pb(px(8.)).child(card)),
                        )
                    })
                    .child(self.render_agent(row, view.agent_open(&row.call_id), palette, cx))
            }
            Some(Block::AgentEnd(end)) => {
                column
                    .pt(px(4.))
                    .child(render_agent_end(end, view.agent_draft(&end.call_id), palette))
            }
            // Results whose every child has its card here: the cards show them (`subsession_card.rs`), no row.
            Some(Block::User {
                text,
                from: Some(nexus_workbench::event::Sender::Session { thread_id, .. }),
                ..
            }) if super::subsession_card::results_on_cards(self, thread_id, text) => {
                return div().into_any_element();
            }
            // A linked session's message: attributed to it, never drawn as the person's (`session-message.tsx`).
            // Its images fold with it, under its text (`session_message.rs`).
            Some(Block::User {
                seq,
                at,
                text,
                images,
                from: Some(from),
                ..
            }) => column
                .pt(px(if first { 28. } else { 14. }))
                .child(self.render_session_message(ix, *seq, *at, text, from, (media.take(), *images), palette, cx)),
            // Another session's message in the agent inbox, alone or in its group (`agent_messages.rs`).
            Some(Block::Inbox(_)) => match self.render_agent_message_slot(ix, palette, cx) {
                Some(group) => column.pt(px(if first { 28. } else { 14. })).child(group),
                None => return div().id(row_id).w_full().into_any_element(),
            },
            Some(Block::Thinking(text, ms)) => {
                let key = super::code_folds::stable_key(&view.starts, ix);
                let open = view.thoughts_open.contains(&key);
                column
                    .pt(top)
                    .child(self.thought_row(ix, key, text, *ms, open, palette, cx))
            }
            // Sent into the turn and not read yet, the message waits on the composer, "On queue" (`code_dock.rs`).
            Some(Block::User { seq, from: None, .. }) if self.waits_on_composer(*seq) => {
                return div().into_any_element();
            }
            Some(Block::User {
                seq,
                at,
                text,
                from: None,
                rewound,
                ..
            }) => {
                let message = self
                    .render_user(
                        UserMessage {
                            seq: *seq,
                            at: *at,
                            text,
                            linked: false,
                            rewound: *rewound,
                            marks: view.find_marks(ix, text),
                            version,
                        },
                        images,
                        palette,
                        cx,
                    )
                    .into_any_element();
                // The session's own first message, landing while the start still moves, takes over where the draft's
                // was, on the same clock (`launch_motion.rs`).
                let message = if ix == 0 {
                    self.launch_part(super::launch_motion::Part::Message, message)
                } else {
                    message
                };
                column.pt(top).child(message)
            }
            Some(Block::Turn {
                seq,
                at,
                status,
                duration_ms,
                cost_usd,
                tokens,
                model,
                agent,
                reverted,
            }) => {
                let turn = TurnFooter {
                    seq: *seq,
                    at: *at,
                    status: *status,
                    duration_ms: *duration_ms,
                    cost_usd: *cost_usd,
                    tokens: *tokens,
                    model: model.clone(),
                    agent: *agent,
                    reverted: *reverted,
                    answer: turn_answer(&view.blocks, ix),
                };
                column
                    .pt(px(if first { 28. } else { 4. }))
                    .child(self.render_turn(turn, palette, cx))
            }
            Some(Block::Tool {
                call_id,
                name,
                summary,
                call,
                error: Some(error),
                ..
            }) => {
                // A refused cloud start reads "Couldn't start", and opens to Gateway's reason, not its JSON.
                let refused = match crate::code::cloud_start(name, call) {
                    Some(crate::code::CloudStart::Refused(reason)) => Some(reason),
                    _ => None,
                };
                column.pt(top).child(self.render_failed_tool(
                    ix,
                    call_id,
                    name,
                    summary,
                    refused.as_deref().unwrap_or(error),
                    refused.is_some(),
                    view.open_errors.contains(call_id),
                    palette,
                    cx,
                ))
            }
            Some(Block::Page { page_id, title, .. }) => {
                column.child(self.render_code_page(ix, page_id, title.as_deref(), palette, cx))
            }
            Some(Block::Tool {
                name, summary, call, ..
            }) => column
                .pt(top)
                .child(self.render_tool(ix, name, summary, call, palette, cx)),
            Some(Block::Error(error, detail)) if crate::machine_view::needs_nexus_sign_in(error) => column
                .pt(top)
                .child(self.render_sign_in_error(ix, error, detail.as_deref(), palette, cx)),
            // The agent is missing or signed out: setup, not a failure.
            Some(Block::Error(error, _)) if crate::setup::agent::gap(error).is_some() => {
                let gap = crate::setup::agent::gap(error).unwrap_or(crate::setup::agent::Gap::SignedOut);
                column.pt(top).child(self.render_agent_error(gap, palette, cx))
            }
            // A watched command's end reads as its step, not as the sentence the agent got (`watched_row.rs`).
            Some(Block::Watched(watch)) => column.pt(top).child(self.render_watched(ix, watch, palette, cx)),
            // The commands the agent left running, and a watched one that went silent: steps too, with their state now
            // (`leftover_row.rs`).
            Some(Block::Notice(text)) if let Some(left) = nexus_workbench::terminal::leftover_notice(text) => {
                let open = view.open_leftovers.contains(left.key());
                column.pt(top).child(super::leftover_row::left_running(
                    self, ix, &left, open, palette, window, cx,
                ))
            }
            Some(Block::Notice(text)) if let Some(silent) = nexus_workbench::terminal::silent_notice(text) => column
                .pt(top)
                .child(super::leftover_row::silent(self, ix, &silent, palette, window, cx)),
            // A project nobody trusted yet: the notice with its answer, Trust project or Keep off (`trust_notice_row.rs`).
            Some(Block::Notice(text)) if let Some(notice) = nexus_workbench::claude_trust::trust_notice(text) => {
                column.pt(top).child(self.render_trust_notice(ix, &notice, palette, cx))
            }
            // The session moved to another plan account, named as the accounts here name it (`account_names.rs`).
            Some(Block::AccountMove { account, name }) => {
                let name = name
                    .clone()
                    .or_else(|| super::account_names::name(self, &view.id, account.as_deref()));
                column.pt(top).child(notice_row(ix, now_on(name.as_deref()), palette))
            }
            // A voice call's end-of-call card, as the Assistant's thread draws it (`session_voice.rs`).
            Some(Block::Voice(summary)) => column
                .pt(top)
                .child(crate::voice::summary_card(ix, summary, palette, window, cx)),
            Some(block) => column.pt(top).child(render_block(
                ix,
                block,
                view.texts.get(ix).cloned().flatten(),
                matches!(block, Block::Text(_))
                    .then(|| self.run_command(&view.id, cx))
                    .flatten(),
                Some(view.list.clone()),
                palette,
                self.context_link_handler(|href, _, _, cx| crate::external_link::open(href, cx), cx),
                self.file_chips(palette, cx),
            )),
            // In a sub-agent's view the tail (the lead's working line) stays out: only the room above the dock.
            None if view.focus.is_some() => column.pb(px(32.)),
            None => match self.render_code_tail(view, palette, cx) {
                // The dock reserves its own space below the list.
                // Under a pinned group the foot fade's height, so it never dims it (`agent_messages.rs`).
                Some(tail) => column
                    .pt(top)
                    .pb(px(if super::inbox_rows::has_pinned(&view.blocks) {
                        super::foot_fade::HEIGHT
                    } else {
                        32.
                    }))
                    .child(tail),
                None => column.pb(px(32.)),
            },
        };
        // Under a message, the row of links to what its answer made (`answer_links.rs`).
        let item = item.children(self.render_answer_links(ix, palette, cx));
        let item = if rail { make_column().child(item) } else { item };
        // A block a message search hit opened at lights up for a moment (`code_jump.rs`).
        let lit = self.jump_lit(ix);
        // While a message is edited, what Send would replace (every row after it) dims under the editor's line.
        let replaced = view
            .editing
            .as_ref()
            .is_some_and(|editing| row_seq.is_some_and(|seq| seq > editing.seq));
        let body = item.children(media);
        let body = if in_fold {
            crate::motion::reveal(fold_id, !place.hidden, Some(body.into_any_element())).into_any_element()
        } else {
            body.into_any_element()
        };
        track_turn(div().id(row_id).w_full(), cx)
            .when(lit, |row| row.bg(palette.selected))
            .when(replaced, |row| row.opacity(message_editor::REPLACED_OPACITY))
            .when(dim, |row| row.opacity(REWOUND_OPACITY))
            .children(lead)
            .child(body)
            .into_any_element()
    }

    /// A message the person sent, with its time and, on hover, Rewind, Edit and Copy (`user-message.tsx`), Rewind's
    /// confirmation once asked, or the editor in its place. A message a rewind took back shows dimmed, with Copy only.
    fn render_user(
        &self,
        message: UserMessage,
        images: Option<AnyElement>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let View::Code(view) = &self.view else {
            return div().into_any_element();
        };
        let UserMessage {
            seq,
            at,
            text,
            linked,
            rewound,
            marks,
            version,
        } = message;
        let copied = view.copied == Some(seq);
        let asking = view.rewinding.as_ref().filter(|rewinding| rewinding.seq == seq);
        let editing = view.editing.as_ref().filter(|editing| editing.seq == seq);
        let actionable = can_act_on(self.runner.is_some(), linked, rewound, view.pending.is_some());
        let running = self.code_running();
        let action = |id: (&'static str, u64), icon: Lucide, tip: &'static str| {
            div()
                .id(id)
                .size(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .tip_icon(tip)
                .child(glyph(icon, palette.faint))
        };
        let live = |button: Stateful<Div>| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .active(|style| style.opacity(0.7))
        };
        let copy = {
            let text = shown_text(text);
            live(action(
                ("user-copy", seq as u64),
                if copied { Lucide::Check } else { Lucide::Copy },
                if copied { "Copied" } else { "Copy your message" },
            ))
            .on_click(cx.listener(move |this, _, _, cx| this.copy_message(seq, text.clone(), cx)))
        };
        let rewind = (actionable && editing.is_none()).then(|| {
            let (now, tip) = action_now(MessageAction::Rewind, running);
            let button = action(("user-rewind", seq as u64), Lucide::Undo2, tip);
            if now {
                live(button).on_click(cx.listener(move |this, _, _, cx| this.ask_rewind(seq, cx)))
            } else {
                button.opacity(0.4)
            }
        });
        // Edit does not wait for the agent: its editor's primary stops the turn first (Stop and send).
        let edit = (actionable && editing.is_none()).then(|| {
            let (now, tip) = action_now(MessageAction::Edit, running);
            let button = action(("user-edit", seq as u64), Lucide::Pencil, tip);
            if now {
                let text = text.to_string();
                live(button)
                    .on_click(cx.listener(move |this, _, window, cx| this.start_edit(seq, text.clone(), window, cx)))
            } else {
                button.opacity(0.4)
            }
        });
        // A proposal (design decision D4): the message's text starts a subsession of this session
        // (`person_subsession.rs`). It does not wait for the agent; one start at a time.
        let subsession = self
            .code_session()
            .filter(|session| editing.is_none() && super::person_subsession::offered(session, actionable, text))
            .map(|session| {
                let button = action(
                    ("user-subsession", seq as u64),
                    Lucide::GitBranch,
                    super::person_subsession::RUN_IN_SUBSESSION,
                );
                if self.subsession_starting() {
                    return button.opacity(0.4);
                }
                let (parent, text) = (session.id.clone(), text.to_string());
                live(button).on_click(cx.listener(move |this, _, window, cx| {
                    this.run_in_subsession(parent.clone(), text.clone(), window, cx)
                }))
            });
        // The time, the receipt's words and the actions show on hover as one fade, and stay while "Copied" or the
        // confirmation shows. The time keeps its place while hidden, so the actions do not move when it shows.
        let keep = copied || asking.is_some();
        let shown = view.hovered_message == Some(seq) || keep;
        let frame =
            view.message_actions
                .borrow_mut()
                .entry(seq)
                .or_default()
                .update(shown, Instant::now(), cx.reduce_motion());
        let time = (at > 0).then(|| {
            let time = div()
                .id(("user-time", seq as u64))
                .text_size(px(12.))
                .text_color(palette.faint)
                .whitespace_nowrap()
                .child(code::message_time(at, code::now_ms()));
            super::message_actions::fade("user-time-fade", time, frame)
        });
        let agent = self
            .code_session()
            .map_or("The agent", |session| nexus_workbench::driver::label(session.agent));
        // Under the bubble, at its right: one check once sent, two once the agent read it. The hover spells it out.
        let dropped = matches!(view.queue.delivery.get(&seq), Some(Delivery::Dropped));
        let receipt = (!rewound && !linked && !dropped && editing.is_none())
            .then(|| receipt_of(seq, &view.reads, &view.blocks))
            .map(|receipt| render_receipt(seq, receipt, agent, frame, palette));
        let count = 1 + usize::from(rewind.is_some()) + usize::from(edit.is_some()) + usize::from(subsession.is_some());
        let actions = h_flex()
            .gap(px(2.))
            .children(rewind)
            .children(edit)
            .children(subsession)
            .child(copy);
        // An edited message's ‹ 2 / 2 ›, always shown, at the footer's left; under an earlier version, its note.
        let pick = |key: i64, to: Option<i64>| -> super::message_versions::Pick {
            Box::new(cx.listener(move |this, _, _, cx| {
                if let View::Code(view) = &mut this.view {
                    view.show_version(key, to);
                    cx.notify();
                }
            }))
        };
        let switcher = version.switch.filter(|_| editing.is_none()).map(|switch| {
            super::message_versions::switcher("session", seq, switch, palette, |to| pick(switch.key, Some(to)))
        });
        let earlier_note = version.switch.filter(|_| version.earlier).map(|switch| {
            super::message_versions::earlier_note("version-back", seq, switch, palette, pick(switch.key, None))
        });
        v_flex()
            .id(("user-message", seq as u64))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let View::Code(view) = &mut this.view {
                    if *hovered {
                        view.hovered_message = Some(seq);
                    } else if view.hovered_message == Some(seq) {
                        view.hovered_message = None;
                    }
                    cx.notify();
                }
            }))
            .w_full()
            .items_end()
            .gap(px(4.))
            .pt(px(10.))
            .map(|column| {
                let content = match editing {
                    // The message's images are the editor's chips now.
                    Some(editing) => v_flex()
                        .w_full()
                        .items_end()
                        .gap(px(8.))
                        .child(render_editor(self, editing, running, palette, cx))
                        .child(message_editor::replaced_line(
                            message_editor::replies_after(&view.blocks, seq),
                            palette,
                        )),
                    None => user_prompt(
                        text.to_string(),
                        marks,
                        images,
                        palette,
                        Some(self.artifact_actions(cx)),
                        Some(self.sent_file_opener(cx)),
                    ),
                };
                // An earlier version being read shows as it was sent: what answered it dims instead.
                let faded = rewound && !version.earlier;
                column.child(
                    div()
                        .w_full()
                        .when(faded, |row| row.opacity(REWOUND_OPACITY))
                        .child(content),
                )
            })
            // Keep the footer's height stable while its hidden actions take no horizontal space. While the message is
            // edited, its time and actions step aside: the editor's own row is the only one.
            .when(editing.is_none(), |column| {
                column.child(
                    h_flex()
                        .h(px(24.))
                        .items_center()
                        .children(switcher)
                        .children(time)
                        .child(super::message_actions::render(seq, actions, count, at > 0, frame))
                        .children(receipt),
                )
            })
            // Not sent: the turn stopped before the agent read it. Waiting or on its way, it is on the composer instead.
            .when(
                matches!(view.queue.delivery.get(&seq), Some(Delivery::Dropped)) && !rewound && !linked,
                |column| {
                    column.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(Delivery::Dropped.note(running, agent, |_| String::new())),
                    )
                },
            )
            .when_some(asking, |column, rewinding| {
                column.child(render_rewind_confirm(
                    rewinding,
                    palette,
                    cx.listener(|this, _, _, cx| this.cancel_rewind(cx)),
                    cx.listener(|this, _, window, cx| this.confirm_rewind(window, cx)),
                ))
            })
            .children(earlier_note.map(|note| div().w_full().pt(px(6.)).child(note)))
            .into_any_element()
    }

    /// What Run on a shell block of session `id` does: run it in the session's Commands (`run_in_side_terminal`). A
    /// server's or a cloud machine's session's Commands run on that machine ([`run_offered`]).
    fn run_command(&self, id: &str, cx: &Context<Self>) -> Option<transcript::RunCommand> {
        let machines = crate::machines::get();
        let offered = run_offered(machines.machine_of(id).as_deref(), |machine| {
            machines.offers(machine, nexus_workbench::terminal::FEATURE)
        });
        if !offered {
            return None;
        }
        let workspace = cx.weak_entity();
        Some(std::sync::Arc::new(move |command, window, cx| {
            let _ = workspace.update(cx, |this, cx| this.run_in_side_terminal(&command, None, window, cx));
        }))
    }

    /// Copy a message's text, and show a check on its Copy for a moment.
    pub(super) fn copy_message(&mut self, seq: i64, text: String, cx: &mut Context<Self>) {
        crate::ui::clipboard::write(text, cx);
        let View::Code(view) = &mut self.view else {
            return;
        };
        view.copied = Some(seq);
        view.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if let View::Code(view) = &mut this.view
                    && view.copied == Some(seq)
                {
                    view.copied = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Ask to rewind to before message `seq`: its confirmation shows under it.
    fn ask_rewind(&mut self, seq: i64, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        view.rewinding = Some(Rewinding {
            seq,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    fn cancel_rewind(&mut self, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view
            && !view.rewinding.as_ref().is_some_and(|rewinding| rewinding.busy)
        {
            view.rewinding = None;
            cx.notify();
        }
    }

    /// Rewind the conversation to before the message being confirmed (`user-message.tsx`'s `rewind(false)`): the
    /// later messages stay, dimmed, and the message goes back to the composer. Files stay as they are.
    fn confirm_rewind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(runner) = &self.runner else {
            return;
        };
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(rewinding) = view.rewinding.as_mut().filter(|rewinding| !rewinding.busy) else {
            return;
        };
        let seq = rewinding.seq;
        // The message as it reads now, before the rewind dims it.
        let Some(prompt) = view.blocks.iter().find_map(|block| match block {
            Block::User {
                seq: at,
                text,
                image_data,
                ..
            } if *at == seq => Some((text.clone(), image_data.clone())),
            _ => None,
        }) else {
            return;
        };
        rewinding.busy = true;
        rewinding.error = None;
        let thread = view.id.clone();
        let rewound = runner.rewind(thread.clone(), seq);
        cx.spawn_in(window, async move |this, cx| {
            let answer = rewound
                .await
                .unwrap_or_else(|_| Err("The rewind was cancelled.".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                let View::Code(view) = &mut this.view else {
                    return;
                };
                if view.id != thread {
                    return;
                }
                match answer {
                    Ok(()) => {
                        view.rewinding = None;
                        // As Edit: the files come back as the composer's cards when they are all still here.
                        let (text, files) = super::attached_files::restorable(&prompt.0, std::path::Path::is_file);
                        this.put_back(&text, window, cx);
                        crate::attachments::append_restored(
                            &mut this.draft,
                            crate::attachments::restored_images(&thread, seq, &prompt.1),
                        );
                        this.attach(
                            files.iter().map(super::attached_files::SentFile::incoming).collect(),
                            cx,
                        );
                        this.refresh_code(cx);
                    }
                    Err(error) => {
                        if let Some(rewinding) = &mut view.rewinding {
                            rewinding.busy = false;
                            rewinding.error = Some(error.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Put a message back in the composer, under anything already typed (`edit-prompt.ts`'s `withRestored`).
    pub(super) fn put_back(&mut self, prompt: &str, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.composer.text.read(cx).value().to_string();
        let text = restored_draft(&draft, prompt);
        self.composer.text.update(cx, |state, cx| {
            state.set_value(super::slash::mention::pills::content(&text), window, cx)
        });
        self.composer
            .edit(cx, |composer, _| composer.empty = text.trim().is_empty());
        self.focus_composer(window, cx);
    }

    /// Edit message `seq` in place: its text goes in an editor where the message was. It opens while the agent runs
    /// too; its primary then stops the turn before it sends (`stop_and_send`).
    fn start_edit(&mut self, seq: i64, text: String, window: &mut Window, cx: &mut Context<Self>) {
        // The files it carried come back as the edit's own cards when they are all still here, not as their paths.
        let (text, files) = super::attached_files::restorable(&text, std::path::Path::is_file);
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true).auto_grow(2, 12));
        input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        // Enter sends and Shift+Enter is a new line, as in the composer.
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send_edit(window, cx);
            }
        });
        let View::Code(view) = &mut self.view else {
            return;
        };
        let images = view
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::User {
                    seq: at, image_data, ..
                } if *at == seq => Some(image_data.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let attachments = message_editor::EditAttachments::new(
            crate::attachments::restored_images(&view.id, seq, &images),
            crate::attachments::Target::Code,
        );
        view.rewinding = None;
        view.editing = Some(Editing::new(seq, input, attachments, subscription));
        // A dictation that writes into an earlier editor goes with it.
        self.cancel_edit_dictation();
        self.quiet_composer_dictation(cx);
        let files = files.iter().map(super::attached_files::SentFile::incoming).collect();
        message_editor::attach(self, files, edit_attachments, cx);
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view
            && view.editing.as_ref().is_none_or(|editing| editing.phase.cancellable())
        {
            view.editing = None;
            self.cancel_edit_dictation();
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    /// Send the edited message (`user-message.tsx`'s `rewind(true)`): rewind to before it, then send the new text with
    /// the editor's attachments. The later messages stay, dimmed; files stay as they are. A failed rewind keeps the
    /// editor open with the error. While the agent runs, it stops the turn first (`stop_and_send`).
    fn send_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.code_running() {
            self.stop_and_send(window, cx);
            return;
        }
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(editing) = view
            .editing
            .as_mut()
            .filter(|editing| editing.phase != message_editor::Phase::Sending)
        else {
            return;
        };
        if editing.attachments.attaching > 0 {
            // An attach is still being read, perhaps one added while the turn stopped: nothing goes yet, and the
            // editor takes keys again.
            editing.phase = message_editor::Phase::Open;
            cx.notify();
            return;
        }
        let text = editing.input.read(cx).value().to_string();
        let draft = editing.attachments.draft.clone();
        let Some([EditCall::Rewind { thread, seq }, EditCall::Send { text, .. }]) =
            edit_calls(&view.id, editing.seq, &text, editing.attachments.count())
        else {
            // Emptied while the turn stopped: nothing goes, and the editor takes keys again.
            editing.phase = message_editor::Phase::Open;
            cx.notify();
            return;
        };
        editing.phase = message_editor::Phase::Sending;
        editing.error = None;
        // Send ends the editor's dictation first: the words in the field go, and none land after.
        self.cancel_edit_dictation();
        let Some(runs) = self.runs(&thread) else {
            return;
        };
        let rewind = runs.call("wb_rewind_message", serde_json::json!({"threadId": thread, "seq": seq}));
        cx.spawn_in(window, async move |this, cx| {
            let rewind = rewind.await.unwrap_or_else(|_| Err("The rewind was cancelled.".into()));
            let rewound = rewind.is_ok();
            let answer = match rewind {
                Ok(_) => message_editor::send_edited(runs, thread.clone(), text.clone(), draft.clone()).await,
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let View::Code(view) = &mut this.view else {
                    return;
                };
                if view.id != thread {
                    return;
                }
                match answer {
                    Ok(_) => {
                        view.editing = None;
                        this.refresh_code(cx);
                        this.focus_composer(window, cx);
                    }
                    Err(error) if rewound => {
                        view.editing = None;
                        this.put_back_prompt(&text, draft, window, cx);
                        this.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
                        this.refresh_code(cx);
                    }
                    Err(error) => {
                        if let Some(editing) = &mut view.editing {
                            editing.phase = message_editor::Phase::Open;
                            editing.error = Some(error.into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Stop and send: stop the running turn as the composer's Stop does (`stop`), wait until the session no longer
    /// runs, then send the edit as usual (`send_edit`). A turn that has not ended after `STOP_CHECKS` looks leaves the
    /// editor open with why, nothing replaced. Cancel drops the wait with the editor.
    fn stop_and_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let thread = view.id.clone();
        let Some(seq) = view
            .editing
            .as_ref()
            .filter(|editing| editing.phase == message_editor::Phase::Open)
            .filter(|editing| !editing.empty(cx))
            .map(|editing| editing.seq)
        else {
            return;
        };
        let Some(runs) = self.runs(&thread) else {
            return;
        };
        runs.interrupt(thread.clone());
        let wait = cx.spawn_in(window, async move |this, cx| {
            for _ in 0..message_editor::STOP_CHECKS {
                cx.background_executor().timer(message_editor::STOP_CHECK).await;
                let done = this.update_in(cx, |this, window, cx| {
                    if this.stopping_edit(&thread, seq).is_none() {
                        return true;
                    }
                    if this.code_running() {
                        return false;
                    }
                    this.send_edit(window, cx);
                    true
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
            if let Err(error) = this.update(cx, |this, cx| {
                if let Some(editing) = this.stopping_edit(&thread, seq) {
                    editing.phase = message_editor::Phase::Open;
                    editing.error = Some(message_editor::STOP_FAILED.into());
                    cx.notify();
                }
            }) {
                log::debug!("Stop and send outlived its window: {error}");
            }
        });
        if let View::Code(view) = &mut self.view
            && let Some(editing) = &mut view.editing
        {
            editing.phase = message_editor::Phase::Stopping;
            editing.error = None;
            editing.hold_stop(wait);
        }
        cx.notify();
    }

    /// The editor on message `seq` of session `thread`, while Stop and send waits for its turn to end.
    fn stopping_edit(&mut self, thread: &str, seq: i64) -> Option<&mut Editing> {
        let View::Code(view) = &mut self.view else {
            return None;
        };
        if view.id != thread {
            return None;
        }
        view.editing
            .as_mut()
            .filter(|editing| editing.seq == seq && editing.phase == message_editor::Phase::Stopping)
    }

    /// Whether "Restore to here" shows on the open session's turns (`session.tsx`'s `revertable`): this build runs
    /// it, nothing runs now, and its turns' files are recorded (a worktree, or a project that is a repository).
    fn can_restore(&self) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        let Some(session) = self.code_session() else {
            return false;
        };
        let repository = session.branch.is_some()
            || self
                .projects
                .iter()
                .any(|project| project.id == session.project_id && project.branch.is_some());
        self.runner.is_some() && view.pending.is_none() && !self.code_running() && repository
    }

    /// Ask "Restore to here" on the turn ending at event `turn`: its confirmation opens and counts the files.
    fn ask_restore(&mut self, turn: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(runner) = self.runner.clone() else {
            return;
        };
        let View::Code(view) = &mut self.view else {
            return;
        };
        if view
            .restoring
            .as_ref()
            .is_some_and(|restoring| matches!(restoring.step, RestoreStep::Restoring(_)))
        {
            return;
        }
        let ask = view.restoring.as_ref().map_or(0, |restoring| restoring.ask) + 1;
        view.restoring = Some(Restoring {
            turn,
            step: RestoreStep::Counting,
            ask,
        });
        let thread = view.id.clone();
        let counted = runner.revert_preview(thread.clone(), turn);
        cx.spawn_in(window, async move |this, cx| {
            let answer = counted.await.unwrap_or_else(|_| Err("The count was cancelled.".into()));
            let _ = this.update(cx, |this, cx| {
                if let View::Code(view) = &mut this.view
                    && view.id == thread
                    && let Some(restoring) = view.restoring.as_mut().filter(|restoring| restoring.ask == ask)
                {
                    restoring.step = match answer {
                        Ok(files) => RestoreStep::Ready(files),
                        Err(error) => RestoreStep::Failed(error.into()),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_restore(&mut self, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view
            && !view
                .restoring
                .as_ref()
                .is_some_and(|restoring| matches!(restoring.step, RestoreStep::Restoring(_)))
        {
            view.restoring = None;
            cx.notify();
        }
    }

    /// Put the files back as they were after the turn being confirmed (`revert-turn.tsx`'s `revert`). Then the
    /// first message it undid goes back in the composer (`session.tsx`'s `onReverted`).
    fn confirm_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(runner) = self.runner.clone() else {
            return;
        };
        let running = self.code_running();
        let View::Code(view) = &mut self.view else {
            return;
        };
        let Some(restoring) = view.restoring.as_mut() else {
            return;
        };
        if running {
            // A turn started after the count: say so, rather than a button that does nothing.
            if matches!(restoring.step, RestoreStep::Ready(_)) {
                restoring.step = RestoreStep::Failed("Stop the agent before restoring".into());
                cx.notify();
            }
            return;
        }
        let RestoreStep::Ready(files) = restoring.step else {
            return;
        };
        let turn = restoring.turn;
        restoring.step = RestoreStep::Restoring(files);
        restoring.ask += 1;
        let ask = restoring.ask;
        // The message to put back, read before the revert dims it.
        let prompt = prompt_after(&view.blocks, turn);
        let thread = view.id.clone();
        let reverted = runner.revert_to_turn(thread.clone(), turn);
        cx.spawn_in(window, async move |this, cx| {
            // Gives up waiting after a minute (`revert.ts`'s `revertDeadline`), so the confirmation can close.
            let deadline = cx.background_executor().timer(REVERT_DEADLINE);
            let answer = match futures::future::select(reverted, deadline).await {
                futures::future::Either::Left((answer, _)) => {
                    answer.unwrap_or_else(|_| Err("The revert was cancelled.".into()))
                }
                futures::future::Either::Right(_) => Err("The revert did not finish. Try again.".into()),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let View::Code(view) = &mut this.view else {
                    return;
                };
                if view.id != thread {
                    return;
                }
                let Some(restoring) = view.restoring.as_mut().filter(|restoring| restoring.ask == ask) else {
                    return;
                };
                match answer {
                    Ok(_) => {
                        view.restoring = None;
                        if let Some(prompt) = &prompt {
                            this.put_back(&prompt.text, window, cx);
                            crate::attachments::append_restored(
                                &mut this.draft,
                                crate::attachments::restored_images(&thread, prompt.seq, &prompt.images),
                            );
                        }
                        this.refresh_code(cx);
                    }
                    Err(error) => restoring.step = RestoreStep::Failed(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A sub-agent's row ([`rows::agent_row`]): Open inspects it, a click folds or opens it.
    fn render_agent(&self, row: &AgentRow, open: bool, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (call, inspect) = (row.call_id.clone(), row.call_id.clone());
        rows::agent_row(
            row,
            open,
            super::crew_line::mark_view(row.mark(), palette),
            palette,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.inspect_subagent(inspect.clone(), window, cx);
            }),
            cx.listener(move |this, _, _, cx| {
                if let View::Code(view) = &mut this.view {
                    view.toggle_agent(&call);
                    cx.notify();
                }
            }),
        )
    }

    /// A failed tool call ([`rows::failed_tool`]): a click opens its error, and Ask to fix messages the agent.
    #[allow(clippy::too_many_arguments)]
    fn render_failed_tool(
        &self,
        ix: usize,
        call_id: &str,
        name: &str,
        summary: &str,
        error: &str,
        couldnt_start: bool,
        open: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let marks = match (&self.view, open) {
            (View::Code(view), true) => view.find_marks_in(ix, super::code_find::Part::ToolOutput, error),
            _ => Vec::new(),
        };
        let fix = fix_request(name, summary, error);
        let call = call_id.to_string();
        rows::failed_tool(
            rows::FailedTool {
                ix,
                call_id,
                name,
                summary,
                error,
                open,
                marks,
                couldnt_start,
            },
            palette,
            cx.listener(move |this, _, _, cx| {
                if let View::Code(view) = &mut this.view {
                    if !view.open_errors.remove(&call) {
                        view.open_errors.insert(call.clone());
                    }
                    cx.notify();
                }
            }),
            crate::canon_preview::transcript_actions()
                .then(|| cx.listener(move |this, _, _, cx| this.ask_to_fix(fix.clone(), cx))),
        )
    }

    /// Ask the agent to fix a failed step: a message to the session, which waits behind a running turn.
    fn ask_to_fix(&mut self, message: String, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else { return };
        match self.routed(&view.id) {
            Some((runs, route)) => runs.send(
                &route,
                nexus_desktop_sessions::send_once::new_id(),
                message,
                Default::default(),
                true,
            ),
            None if self.session_key(&view.id).route().is_none() => self
                .composer
                .set_note(Some(super::cloud_view::STILL_OPENING.into()), cx),
            None => self.composer.set_note(Some(self.read_only_note()), cx),
        }
        cx.notify();
    }

    /// A turn's end: the shared answer footer (`answer_footer.rs`, one look with chat). The footer shows the agent's mark
    /// and the status if the turn did not finish. The title bar already shows the session's cost, so the
    /// model, the cost, how long it worked and its tokens wait in the mark's tooltip. On hover anywhere in
    /// the answer, "Restore to here", Fork (a new session from this turn) and Copy, with Restore's confirmation under it once asked.
    /// The answer's time shows with them, after the mark, as the person's time does under a message: when the turn ended,
    /// with the exact time in its tooltip.
    fn render_turn(&self, turn: TurnFooter, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        /// The gap between a turn footer's parts.
        const TURN_GAP: f32 = 8.;
        let View::Code(view) = &self.view else {
            return div().into_any_element();
        };
        let TurnFooter {
            seq,
            at,
            status,
            duration_ms,
            cost_usd,
            tokens,
            model,
            agent,
            reverted,
            answer,
        } = turn;
        let asking = view.restoring.as_ref().filter(|restoring| restoring.turn == seq);
        // Its own key in the copied slot, apart from the messages' seqs.
        let copy_key = -seq - 1;
        let copied = view.copied == Some(copy_key);
        let forking = view.forking == Some(seq);
        let keep = asking.is_some() || copied || forking;
        let hovered = view.hovered_turn.is_some_and(|(_, turn)| turn == seq);
        // The time, the model and cost line and the actions fade as one, on the same motion as a message's footer.
        let frame = view.message_actions.borrow_mut().entry(copy_key).or_default().update(
            keep || hovered,
            Instant::now(),
            cx.reduce_motion(),
        );
        let restore = (!reverted && self.can_restore()).then(|| {
            super::answer_footer::hover_button(
                ("turn-restore", seq as u64),
                Lucide::RotateCcwClock,
                "Restore to here",
                palette,
            )
            .when(asking.is_some(), |button| button.bg(palette.selected))
            .on_click(cx.listener(move |this, _, window, cx| this.ask_restore(seq, window, cx)))
        });
        let fork = (!reverted && view.pending.is_none() && self.runs(&view.id).is_some()).then(|| {
            let id = view.id.clone();
            let button = super::answer_footer::hover_button(
                ("turn-fork", seq as u64),
                Lucide::GitFork,
                if forking { "Forking…" } else { "Fork from here" },
                palette,
            );
            // One fork at a time: a second click while the worktree is made would make a second session.
            if view.forking.is_some() || self.code_state.forking.is_some() {
                return button.opacity(0.4).cursor_default();
            }
            button.on_click(cx.listener(move |this, _, window, cx| {
                if let View::Code(view) = &mut this.view {
                    view.forking = Some(seq);
                }
                this.fork_session(id.clone(), Some(seq), None, window, cx);
            }))
        });
        let copy = answer.filter(|text| !text.trim().is_empty()).map(|text| {
            super::answer_footer::hover_button(
                ("turn-copy", seq as u64),
                if copied { Lucide::Check } else { Lucide::Copy },
                if copied { "Copied" } else { "Copy" },
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.copy_message(copy_key, text.clone(), cx)))
        });
        let ended = match status {
            TurnStatus::Interrupted => Some("Stopped"),
            TurnStatus::Error => Some("Failed"),
            TurnStatus::Completed => None,
        };
        let name = model.as_deref().map(code::model_label);
        let about = [
            // On the person's plan the turn's dollar figure is only an API-price estimate: left out.
            Some(super::answer_footer::words(
                name.as_deref(),
                cost_usd.filter(|_| !self.code_session().is_some_and(|session| session.plan_billed())),
                None,
            ))
            .filter(|words| !words.is_empty()),
            (duration_ms > 0).then(|| format!("Worked for {}", format::duration_precise(duration_ms))),
            (tokens > 0).then(|| format!("{} tokens", format::compact(tokens))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        // Hidden, the time takes no room, so "Stopped" or "Failed" starts at the answer's edge. On hover it widens
        // in and the words slide right to make room. The slot carries its own gap and gives back the row's.
        let time = (at > 0).then(|| {
            let time = div()
                .id(("turn-time", seq as u64))
                .flex_none()
                .pr(px(TURN_GAP))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(palette.faint)
                .whitespace_nowrap()
                .child(code::message_time(at, code::now_ms()));
            div().flex_none().ml(px(-TURN_GAP)).child(crate::motion::reveal_width(
                ("turn-time-slot", seq as u64),
                keep || hovered,
                Some(super::message_actions::fade("turn-time-fade", time, frame)),
            ))
        });
        v_flex()
            .w_full()
            .gap(px(4.))
            .child(
                h_flex()
                    .w_full()
                    .h(px(28.))
                    .gap(px(TURN_GAP))
                    .when(reverted, |row| row.opacity(0.5))
                    .children(time)
                    .child(super::answer_footer::line(
                        ("turn-line", seq as u64),
                        ended.map(str::to_string).unwrap_or_default(),
                        (!about.is_empty()).then(|| about.into()),
                        agent.or_else(|| self.code_session().map(|session| session.agent)),
                        status == TurnStatus::Error,
                        frame,
                        palette,
                    ))
                    .child(div().flex_1())
                    .child(super::message_actions::fade(
                        "turn-actions-fade",
                        h_flex()
                            .flex_none()
                            .gap(px(2.))
                            .children(restore)
                            .children(fork)
                            .children(copy),
                        frame,
                    )),
            )
            .when_some(asking, |column, restoring| {
                column.child(h_flex().w_full().justify_end().child(render_restore_confirm(
                    &restoring.step,
                    palette,
                    cx.listener(|this, _, _, cx| this.cancel_restore(cx)),
                    cx.listener(|this, _, window, cx| this.confirm_restore(window, cx)),
                )))
            })
            .into_any_element()
    }

    /// Implement the plan the agent waits on in a new session (`plan-card.tsx`'s `implementElsewhere`): a fresh
    /// session in the same project, with the same agent and model, in Auto-accept edits, starts on the plan. Once it
    /// is made, this session is told to stop (`pending_created`), so a failure loses nothing.
    pub(super) fn implement_in_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.runner.is_none() {
            return;
        }
        let View::Code(view) = &self.view else {
            return;
        };
        let Some(Block::Approval {
            request_id,
            tool,
            input,
            ..
        }) = code::pending_approval(&view.blocks)
        else {
            return;
        };
        if tool != PLAN_TOOL || plan_of(input).trim().is_empty() {
            return;
        }
        let Some(session) = self.code_session() else {
            return;
        };
        let (new, moved) = implement_elsewhere(session, request_id, plan_of(input));
        self.start_pending(new, None, window, cx);
        self.open_chat
            .edit_head(cx, |head| head.set_title(moved.title.clone().into()));
        if let View::Code(view) = &mut self.view
            && let Some(pending) = &mut view.pending
        {
            pending.moved_from = Some(moved);
        }
        cx.notify();
    }

    /// What follows the blocks: a note while the session opens or when it is empty, the draft's message, the working
    /// line, why the session could not start, or why it could not be read.
    fn render_code_tail(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = view.pending.is_some();
        let cloud = view.pending.as_ref().is_some_and(|pending| pending.cloud.is_some());
        let mut tail = Vec::new();
        // A cloud session's machine coming up (or waking) shows its line above the composer instead (`cloud_view.rs`).
        if !pending && !view.loaded && view.error.is_none() && !self.machine_coming(view) {
            // A sleeping cloud session opens from Gateway's history (`machines/history.rs`): until it shows, its note
            // says it is on its way, that there is none, or why it failed.
            let asleep = self.open_session_asleep() && !self.cloud_delivering(&view.id);
            let note = if asleep {
                self.asleep_note(view)
            } else {
                super::cloud_view::AsleepNote::Opening
            };
            tail.push(self.render_asleep_note(note, palette, cx));
        }
        // One whose agent works, or with a message on its way, is not empty: its transcript is still to come.
        if !pending && view.loaded && view.blocks.is_empty() && !self.code_running() {
            tail.push(if self.cloud_delivering(&view.id) {
                self.render_asleep_note(super::cloud_view::AsleepNote::Opening, palette, cx)
            } else {
                div()
                    .text_sm()
                    .text_color(palette.faint)
                    .child("Nothing in this session yet")
                    .into_any_element()
            });
        }
        // The answer the agent is still writing, until its text event lands.
        if let Some((_, text)) = &view.streamed {
            tail.push(
                render_block(
                    usize::MAX,
                    &Block::Text(String::new()),
                    Some(text.clone()),
                    None,
                    Some(view.list.clone()),
                    palette,
                    self.context_link_handler(|href, _, _, cx| crate::external_link::open(href, cx), cx),
                    self.file_chips(palette, cx),
                )
                .into_any_element(),
            );
        }
        // The draft's message, until the session's own events replace it: at the first message's place (its 28px
        // top), so nothing moves when they do. A session started from the home rides the start's clock
        // (`launch_motion.rs`); one started from another session arrives as a chat message does.
        // A cloud session's first message waits for its machine, and says so.
        if let Some(pending) = view.pending.as_ref() {
            let waits = pending.failed.is_none() && pending.cloud.as_ref().is_some_and(|start| start.waiting.is_open());
            let sends_when = super::cloud_codex::sends_when(view);
            let message = v_flex()
                .w_full()
                .gap(px(4.))
                .child(user_prompt(
                    pending.new.text.clone(),
                    Vec::new(),
                    (!pending.images.is_empty()).then(|| {
                        self.sent_images(
                            format!("pending-images-{}", view.id),
                            pending.images.clone(),
                            palette,
                            cx,
                        )
                    }),
                    palette,
                    Some(self.artifact_actions(cx)),
                    Some(self.sent_file_opener(cx)),
                ))
                // One check: Nexus has it, the agent doesn't yet. Waiting for the machine also says how long a start
                // usually takes.
                .when(waits, |message| {
                    let words = if sends_when == crate::cloud::words::SENDS_WHEN_READY {
                        super::cloud_view::sends_when_ready(pending.cloud.as_ref())
                    } else {
                        sends_when.to_string()
                    };
                    message.child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .debug_selector(|| "pending-sends-when-ready".into())
                            .child(render_waiting_receipt(
                                "pending-receipt",
                                words.into(),
                                crate::i18n::tr(super::cloud_outgoing::NOT_READ_YET),
                                palette,
                            )),
                    )
                });
            tail.push(if self.launch_owns_arrival(cx) {
                self.launch_part(super::launch_motion::Part::Message, message.into_any_element())
            } else {
                motion::arrive(message, ElementId::Name(format!("arrive-{}", view.id).into()), 12.).into_any_element()
            });
        }
        // Messages sent that the session has not logged yet, where they will land, until the log's own message takes
        // their place (`pending_sends.rs`, `cloud_outgoing.rs`).
        let waiting = self.cloud_delivering(&view.id);
        let outgoing = pending_sends::shown_in_transcript(
            &self.cloud_ui.outgoing,
            &view.id,
            &view.blocks,
            waiting,
            self.code_running(),
        );
        for (ix, text) in outgoing.into_iter().enumerate() {
            tail.push(self.render_outgoing_message(&view.id, ix, text, waiting, palette, cx));
        }
        // A message its machine refused: the bubble stays, with "Not sent", why, Try again and Edit.
        for (ix, refused) in self.cloud_ui.outgoing.refused(&view.id).iter().enumerate() {
            let line = super::cloud_outgoing::refused_line(
                ix,
                &refused.error,
                palette,
                cx.listener(move |this, _, _, cx| this.retry_refused(ix, cx)),
                cx.listener(move |this, _, window, cx| this.edit_refused(ix, window, cx)),
            );
            tail.push(
                v_flex()
                    .w_full()
                    .items_end()
                    .gap(px(4.))
                    .pt(px(10.))
                    .debug_selector(move || format!("refused-message-{ix}"))
                    .child(user_prompt(
                        refused.text.clone(),
                        Vec::new(),
                        None,
                        palette,
                        Some(self.artifact_actions(cx)),
                        Some(self.sent_file_opener(cx)),
                    ))
                    .child(line)
                    .into_any_element(),
            );
        }
        // Cloud startup has its own status line.
        if !cloud {
            tail.extend(
                self.render_working(view, palette)
                    .map(|working| self.launch_part(super::launch_motion::Part::Working, working)),
            );
            // Other sessions' messages still waiting: the tail's last part, 8 px under the working line.
            let after = !tail.is_empty();
            tail.extend(self.render_pinned_agent_messages(view, palette, cx).map(|group| {
                div()
                    .when(after, |group| group.mt(px(-6.)))
                    .child(group)
                    .into_any_element()
            }));
            let failed = view.pending.as_ref().and_then(|pending| pending.failed.clone());
            // A missing Nexus sign-in is setup, not a failure: its line with Sign in (`nexus_sign_in.rs`).
            // Drawn each frame, so it leaves with its motion once the sign-in starts the session again.
            let sign_in = failed.as_deref().and_then(|error| self.start_sign_in_line(error, cx));
            let setup = sign_in.is_some();
            let fixer = self.fixer(cx);
            tail.extend(crate::setup::slot("start-sign-in", sign_in, &fixer, palette, cx));
            if let Some(pending) = view.pending.as_ref()
                && let Some(error) = failed.filter(|_| !setup)
            {
                // An agent that is missing or signed out is setup: its line installs or signs it in, then starts again.
                tail.push(match crate::setup::agent::gap(&error) {
                    Some(gap) => self.render_start_setup(&view.id, pending.new.agent, gap, palette, cx),
                    None => rows::start_failed(
                        error,
                        palette,
                        cx.listener(|this, _, window, cx| this.retry_pending(window, cx)),
                        cx.listener(|this, _, window, cx| this.edit_pending(window, cx)),
                    )
                    .into_any_element(),
                });
            }
        }
        // A failed `/compact`: what failed, with Try again (`compaction.rs`).
        let failed = self.compaction_failed_line(view, cx);
        let fixer = self.fixer(cx);
        tail.extend(crate::setup::slot("compaction-failed", failed, &fixer, palette, cx));
        if let Some(error) = view.error.clone().filter(|_| !view.is_draft()) {
            tail.push(
                div()
                    .text_sm()
                    .text_color(palette.destructive)
                    .child(with_copy(div().child(error.clone()), error, palette))
                    .child(
                        Button::new("code-log-retry")
                            .ghost()
                            .label("Try again")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_code_log(cx))),
                    )
                    .into_any_element(),
            );
        }
        (!tail.is_empty()).then(|| v_flex().gap(px(14.)).children(tail).into_any_element())
    }

    /// A message on its way to session `session` that its log does not show yet: the person's bubble. To a machine
    /// that is waking (`waiting`), it has one check and what it waits for (`cloud_outgoing.rs`); otherwise the now line
    /// under it speaks (`pending_sends.rs`). It arrives as a sent message does.
    fn render_outgoing_message(
        &self,
        session: &str,
        ix: usize,
        text: &str,
        waiting: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let message = v_flex()
            .w_full()
            .items_end()
            .gap(px(4.))
            .pt(px(10.))
            .debug_selector(move || format!("outgoing-message-{ix}"))
            .child(user_prompt(
                text.to_string(),
                Vec::new(),
                None,
                palette,
                Some(self.artifact_actions(cx)),
                Some(self.sent_file_opener(cx)),
            ))
            .when(waiting, |message| {
                message.child(render_waiting_receipt(
                    ("outgoing-receipt", ix),
                    crate::i18n::tr(super::cloud_outgoing::WAITING_WORDS),
                    crate::i18n::tr(super::cloud_outgoing::NOT_READ_YET),
                    palette,
                ))
            });
        motion::arrive(
            message,
            ElementId::Name(format!("arrive-outgoing-{session}-{ix}").into()),
            12.,
        )
        .into_any_element()
    }

    /// The now line at the end of the transcript: the one spinner for the session's
    /// agent, what it is doing right now ("Running" + the command in mono, "Reading" + the file, "Thinking"), for how
    /// long, and "Esc to stop". While it waits on the person the card above the composer speaks: the line holds a
    /// pause mark and no spinner. The turn's cost so far shows beside the top bar's amount: cost has one home.
    fn render_working(&self, view: &CodeView, palette: Palette) -> Option<AnyElement> {
        let since = view.working_since?;
        let pending = view
            .pending
            .as_ref()
            .map(|pending| start_words(&pending.new, pending.cloud.is_some()));
        let waiting = matches!(code::pending_approval(&view.blocks), Some(_));
        // A message on its way starts the line before its turn does (`pending_sends.rs`).
        let sending = self.sending_here(view);
        if pending.is_none() && !waiting && !sending && !self.code_running() {
            return None;
        }
        let start = pending
            .map(|words| (words, None))
            .or_else(|| {
                setup_running(&view.blocks).map(|command| ("Running the setup script".to_string(), Some(command)))
            })
            .or_else(|| sending.then(|| (self.sending_words(view), None)));
        let (now, verb, target) = now_line(start, waiting, now_doing(&view.blocks), thought_summary(&view.blocks));
        let line = working_line(
            now,
            verb,
            target,
            since,
            // Nothing runs to stop until the turn begins.
            now != Now::Waiting && view.pending.is_none() && !sending,
            turn_seed(&view.id, &view.blocks),
            palette,
        );
        Some(
            div()
                .debug_selector(|| "code-working-line".into())
                .child(line)
                .into_any_element(),
        )
    }

    /// A session that failed because its server is not signed in to Nexus: why, then a button that opens Settings ›
    /// Remote servers with that server's sign-in started (`Machines::ask_sign_in`). On a machine that is not one of
    /// the servers, the error alone.
    fn render_sign_in_error(
        &self,
        ix: usize,
        error: &str,
        detail: Option<&str>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = error_row(ix, error, detail, palette);
        let machine = self.code_session().and_then(|session| session.machine.clone());
        let Some(server) = machine.and_then(|machine| {
            crate::machines::get()
                .servers()
                .into_iter()
                .find(|server| server.id == machine)
        }) else {
            return text.into_any_element();
        };
        let id = server.id.clone();
        v_flex()
            .gap(px(10.))
            .child(text)
            .child(
                h_flex().child(
                    div()
                        .id(("sign-in-server", ix))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(palette.border)
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .child(format!("Sign {} in to Nexus", server.name))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            crate::machines::get().ask_sign_in(&id);
                            this.open_settings(SettingsSection::Page(PageId::Servers), window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    /// Under the session: its cloud machine's line while it comes up, then the dock.
    fn render_code_dock(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        // While Codex's code waits, its card stands in for the start line (`cloud_codex.rs`).
        let start = super::cloud_codex::render(view, self.plan_probe.local_reading(), palette, cx)
            .or_else(|| self.render_start_line(view, palette, cx));
        let asleep = match start {
            None => super::cloud_asleep::row(self, view, palette, cx),
            Some(_) => None,
        };
        let notices: Vec<_> = [start, asleep, self.render_browser_permission(&view.id, palette, cx)]
            .into_iter()
            .flatten()
            .collect();
        if notices.is_empty() {
            view.dock.tray_layout.clear_notices();
        }
        let notices = (!notices.is_empty()).then(|| {
            div()
                .relative()
                .w_full()
                .child(view.dock.tray_layout.measure_notices(cx))
                .child(v_flex().w_full().gap(px(8.)).children(notices))
                .into_any_element()
        });
        let priority = self.open_secret_request().is_some()
            || matches!(code::pending_approval(&view.blocks), Some(Block::Approval { tool, .. }) if tool == QUESTION_TOOL || tool == PLAN_TOOL);
        let activity = self.side.command_activity(cx);
        let permissions =
            !priority && !view.dock.permissions.reviewing && !view.dock.permissions.pending(&view.blocks).is_empty();
        let groups = usize::from(activity.is_some()) + usize::from(permissions);
        let limit = view.dock.tray_layout.budget(&self.code_pane, groups);
        if let Some(activity) = &activity {
            activity.update(cx, |activity, cx| {
                activity.set_inline_limit(if priority { crate::command_tray::HEADER } else { limit }, cx)
            });
        }
        // A composer taller than its limit scrolls. A scroll box clips to its bounds, and that cut the composer's soft
        // shadow into a dark square around it, so the dock is a plain box until it must scroll. Then `halo_room` keeps
        // the ring and the shadow's nearest part inside the clip. The limit and the measure are the content's, without
        // that room.
        let dock = div()
            .id("code-primary-dock")
            .debug_selector(|| "code-primary-dock".into())
            .min_h(px(0.));
        let dock = if view.dock.tray_layout.primary_scrolls(&self.code_pane, groups) {
            let room = 2. * super::composer::HALO_WIDTH;
            let limit = view.dock.tray_layout.primary_limit(&self.code_pane, groups);
            super::composer::halo_room(dock.max_h(px(limit + room)).overflow_y_scroll())
        } else {
            dock
        };
        let dock = dock.child(
            div()
                .relative()
                .child(view.dock.tray_layout.measure_composer(cx))
                .child(self.render_dock(view, palette, cx)),
        );
        let dock = v_flex()
            .w_full()
            .gap(px(8.))
            .children(notices)
            .children(activity)
            .when(permissions, |tray| {
                tray.children(self.render_permission_queue(view, palette, limit, cx))
            })
            .child(dock)
            .into_any_element();
        dock
    }

    /// The composer; the question the agent waits on, in its place; or why it is read-only.
    fn render_dock(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(switch) = &view.agent_switch {
            return self.render_agent_switch(switch, palette, cx);
        }
        if self.runner.is_none() {
            // The composer, dimmed under who runs the session (`read_only.rs`); the questions it may wait on are
            // answered where it runs.
            let composer = self.render_code_composer(view, palette, cx).into_any_element();
            return self.render_owned_dock(true, composer, palette, cx);
        }
        let dock = self.render_code_dock_card(view, palette, cx);
        // Taken over: the composer brightens in place while the line leaves.
        let dock = self.render_owned_dock(false, dock, palette, cx);
        // While a message is edited, the editor is the one place to type.
        if view.editing.is_some() {
            return message_editor::quiet(dock);
        }
        // Over a question or an approval too: a sub-agent's question outlives the Interrupt.
        match self.render_still_running(view, palette, cx) {
            Some(still) => v_flex()
                .w_full()
                .gap(px(8.))
                .child(still)
                .child(dock)
                .into_any_element(),
            None => dock,
        }
    }

    /// What the dock holds: a secret request, the question or approval the agent waits on, or the composer.
    fn render_code_dock_card(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(card) = super::acp_review::card(self, crate::windows::acp_review::Placement::Dock, cx) {
            return card.into_any_element();
        }
        if let Some(session) = self.code_session()
            && let Some(choice) = session.start_choices.first()
        {
            return self.render_session_start(view, choice, session.start_choices.len(), palette, cx);
        }
        // An agent's request that asks the person first (`action_card.rs`), after the session-start card.
        if let Some(session) = self.code_session()
            && let Some(request) = session.action_requests.first()
        {
            return super::action_card::render_app_action_card(
                &view.action_card,
                request,
                session.action_requests.len(),
                palette,
                cx,
            );
        }
        // A request for a secret comes before the agent's questions, as in the Nexus app.
        if let Some(request) = self.open_secret_request() {
            return self.render_secret_card(view, &request, palette, cx);
        }
        match code::pending_approval(&view.blocks) {
            Some(Block::Approval { tool, input, .. }) if tool == QUESTION_TOOL => {
                self.render_question(view, input, palette, cx)
            }
            Some(Block::Approval { tool, input, .. }) if tool == PLAN_TOOL => {
                self.render_plan(view, input, palette, cx)
            }
            _ => v_flex()
                .w_full()
                .gap(px(8.))
                .child(self.render_code_composer(view, palette, cx))
                .into_any_element(),
        }
    }
}

/// The open Code session's minimap state.
fn code_minimap(this: &mut Workspace) -> Option<&mut super::minimap::MinimapState> {
    match &mut this.view {
        View::Code(view) => Some(&mut view.minimap),
        _ => None,
    }
}

/// What a turn's footer shows: how and when the turn ended, and its answer's text for Copy.
struct TurnFooter {
    seq: i64,
    /// When the turn ended (ms since 1970); 0 when the log has no time, and then no time shows.
    at: i64,
    status: TurnStatus,
    duration_ms: u64,
    cost_usd: Option<f64>,
    tokens: u64,
    model: Option<String>,
    agent: Option<nexus_workbench::event::SessionAgent>,
    reverted: bool,
    answer: Option<String>,
}

/// The arrow that brings the transcript back to its end, while it is scrolled up (`transcript.rs`'s, for the list), as
/// Mod+End does. With `unseen` blocks arrived since the reader left the end, it says "N new" (`code_scrollback.rs`).
fn render_jump(unseen: usize, phase: motion::Phase, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let button = super::code_scrollback::jump_face(jump_circle("jump-to-latest", palette), unseen, palette)
        .on_click(cx.listener(|this, _, _, cx| this.move_code(CodeView::go_latest, cx)));
    h_flex()
        .absolute()
        .bottom(px(12.))
        .left_0()
        .right_0()
        .justify_center()
        .child(phase.menu("code-jump", 6., button))
}

/// One transcript entry drawn (`composer::transcript_block`).
pub(super) use nexus_desktop_composer::transcript_block::render_block;

/// A sub-agent's state as a shape (`composer::status_marks`).
pub(super) use nexus_desktop_composer::status_marks::agent_mark;

/// Tools whose calls take no row (`sessions::code_folds`).
pub(super) use nexus_desktop_sessions::code_folds::hidden_tool;

/// A person's message, as `Workspace::render_user` draws it.
struct UserMessage<'a> {
    seq: i64,
    at: i64,
    text: &'a str,
    linked: bool,
    rewound: bool,
    /// Find's matches in the text.
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    /// Its place among an edited message's versions: the switcher, and whether it is an earlier one being read.
    version: super::message_versions::Row,
}

/// How long a restore may run before its confirmation gives up waiting (`revert.ts`'s `REVERT_DEADLINE_MS`).
const REVERT_DEADLINE: Duration = Duration::from_secs(60);

/// Where the open session holds the attachments of the message being edited ([`message_editor::Slot`]).
pub(super) fn edit_attachments(this: &mut Workspace) -> Option<&mut message_editor::EditAttachments> {
    match &mut this.view {
        View::Code(view) => view.editing.as_mut().map(|editing| &mut editing.attachments),
        _ => None,
    }
}

/// The editor in a message's place (`message_editor.rs`): the composer's field with the message's attachments, then
/// the + that attaches, the mic, Esc, Cancel and Send, or, while the agent runs, why it waits, the mic and Stop and
/// send.
fn render_editor(
    this: &Workspace,
    editing: &Editing,
    running: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let phase = editing.phase;
    let empty = editing.empty(cx);
    let parts = editing.attachments.parts(edit_attachments, palette, cx);
    let cancel = super::code_dock::answer_button("edit-cancel", "Cancel", false, phase.cancellable(), palette)
        .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx)));
    let send = message_editor::send_button("edit-send", phase, running, editing.error.is_some(), empty, palette)
        .on_click(cx.listener(|this, _, window, cx| this.send_edit(window, cx)));
    let dictation = this.render_edit_dictation(&editing.input, palette, cx);
    message_editor::render(
        &editing.input,
        Some(parts),
        None,
        editing.error.clone(),
        Some(dictation),
        running,
        cancel,
        send,
        palette,
    )
    // Esc stops the editor's dictation, then leaves the editor, as the Nexus app's.
    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "escape" {
            return;
        }
        cx.stop_propagation();
        match message_editor::escape(this.dictation.listening_in(None, Field::Editor)) {
            message_editor::Escape::StopDictation => this.stop_dictation(cx),
            message_editor::Escape::Cancel => this.cancel_edit(window, cx),
        }
    }))
}

impl Workspace {
    /// The transcript's view, cached, where the transcript's area was.
    pub(in crate::workspace) fn render_code_transcript(&self) -> AnyElement {
        self.code_state
            .transcript
            .clone()
            .cached(super::pane::transcript_style())
            .into_any_element()
    }

    /// Draw the open Code session's transcript again, and not the views that observe the Workspace.
    pub(in crate::workspace) fn notify_code_view(&self, cx: &mut Context<Self>) {
        self.code_state.transcript.update(cx, |_, cx| cx.notify());
    }

    /// Send `event` as the Code view does. The Workspace answers it in [`Workspace::on_code_view_event`].
    pub(in crate::workspace) fn emit_code_view(&self, event: CodeViewEvent, cx: &mut Context<Self>) {
        self.code_state.transcript.update(cx, |_, cx| cx.emit(event));
    }

    pub(in crate::workspace) fn on_code_view_event(&mut self, event: &CodeViewEvent, cx: &mut Context<Self>) {
        match event.clone() {
            CodeViewEvent::OpenFile { call, path, line } => self.open_tool_file(call, path, line, cx),
            CodeViewEvent::Approve { request } => {
                self.answer_tool_request(request, nexus_workbench::event::Decision::Allow, None, cx)
            }
            CodeViewEvent::Deny { request } => {
                self.answer_tool_request(request, nexus_workbench::event::Decision::Deny, None, cx)
            }
            CodeViewEvent::Stop { thread } => {
                if let Some(runs) = self.runs(&thread) {
                    runs.stop(thread);
                }
                cx.notify();
            }
        }
    }
}

use nexus_desktop_sessions::transcript_sync as sync;
mod transcript_view;
pub(super) use transcript_view::{CodeTranscript, CodeViewEvent};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod jump_tests;

#[cfg(test)]
pub(super) use nexus_desktop_sessions::transcript_reading::{
    AgentAt, MovedFrom, Receipt, older_blocks, place_in_focus, restore_question,
};
pub(super) use nexus_desktop_sessions::transcript_reading::{
    MovedOnCall, missing_session, moved_on, prompt_after, receipt_of, run_offered,
};

/// What a sleeping cloud session shows when Gateway holds none of its messages (cloud history off for the
/// organization, or a session from before it was kept) and its machine has not been read.
pub(super) const ASLEEP_UNREAD: &str = "Its messages show here once you send one.";

#[cfg(test)]
#[path = "code_focus_tests.rs"]
mod focus_tests;
#[cfg(test)]
#[path = "tool_row_editor_tests.rs"]
mod tool_row_editor_tests;
#[cfg(test)]
#[path = "watched_row_tests.rs"]
mod watched_row_tests;

#[cfg(test)]
#[path = "code_view_scroll_tests.rs"]
mod scroll_tests;

#[cfg(test)]
#[path = "code_view/transcript_view_tests.rs"]
mod transcript_view_tests;

#[cfg(test)]
mod notice_tests {
    use super::{Palette, notice_row};
    // `gpui_kit::*` brings a `test` attribute of its own: the standard one is named, so `#[gpui_kit::test]` expands.
    use core::prelude::v1::test;
    use gpui_kit::prelude::*;
    use gpui_kit::*;

    struct Column {
        width: f32,
        text: String,
    }

    impl Render for Column {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(self.width)).child(notice_row(
                0,
                self.text.clone(),
                Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark),
            ))
        }
    }

    #[gpui_kit::test]
    fn long_notice_wraps_inside_the_column(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (column, cx) = cx.add_window_view(|_, _| Column {
            width: 300.,
            text: "Compacted.".into(),
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let one_line = cx.debug_bounds("notice-text").expect("the notice is drawn").size.height;
        column.update(cx, |column, cx| {
            column.text =
                "The provider requested a command outside the workbench, and this notice is longer than the column."
                    .into();
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let shown = cx.debug_bounds("notice-text").expect("the notice is drawn");
        assert!(shown.right() <= px(300.), "{shown:?} runs past the column");
        assert!(shown.size.height >= one_line * 2., "{shown:?} kept one line");
        // A hairline (16) and the gap (10) stay before the text.
        assert!(shown.left() >= px(26.), "{shown:?} covers the hairline");
    }
}

/// An error, its detail and a notice can be selected and copied, as a message can.
#[cfg(test)]
mod copy_tests {
    use super::{Palette, error_row, notice_row};
    // `gpui_kit::*` brings a `test` attribute of its own: the standard one is named, so `#[gpui_kit::test]` expands.
    use core::prelude::v1::test;
    use gpui_kit::base::{TextSelection, TextSelectionLayer};
    use gpui_kit::prelude::*;
    use gpui_kit::*;

    struct Rows;

    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            div().size_full().child(TextSelectionLayer).child(
                div()
                    .w(px(600.))
                    .child(error_row(
                        0,
                        "Antigravity could not start (exit 1).",
                        Some("bwrap failed: No such file or directory"),
                        palette,
                    ))
                    .child(notice_row(1, "Compacted the conversation.".into(), palette)),
            )
        }
    }

    /// Double-clicks the first word of the text under `selector`, `inset` from its left edge, and reads the selection.
    fn first_word(selector: &'static str, inset: f32, cx: &mut VisualTestContext) -> String {
        let bounds = cx.debug_bounds(selector).expect("the row is drawn");
        let at = point(bounds.left() + px(inset), bounds.center().y);
        cx.simulate_event(MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count: 2,
            modifiers: Modifiers::none(),
            first_mouse: false,
        });
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            TextSelection::selected_text(window, cx).to_string()
        })
    }

    #[gpui_kit::test]
    fn error_its_detail_and_notice_text_can_be_selected(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Rows);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(first_word("error-text", 4., cx), "Antigravity");
        // The detail's box has 12 of padding before its text.
        assert_eq!(first_word("error-detail", 16., cx), "bwrap");
        assert_eq!(first_word("notice-text", 4., cx), "Compacted");
    }

    /// An error's Copy puts the error and what the agent printed under it on the clipboard, in one click.
    #[gpui_kit::test]
    fn copy_takes_the_error_and_its_detail(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Rows);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let copy = cx.debug_bounds("code-copy").expect("the error's Copy is drawn");
        cx.simulate_click(copy.center(), Modifiers::none());
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
            Some("Antigravity could not start (exit 1).\n\nbwrap failed: No such file or directory")
        );
    }
}

/// A Code send held until what it waits for clears (`held_send.rs`).
impl Workspace {
    /// The place a held send belongs to: the open Code session (or its draft view), or New session.
    fn held_place(&self) -> Option<String> {
        match &self.view {
            View::Code(view) => Some(view.id.clone()),
            View::NewCode => Some("new".into()),
            _ => None,
        }
    }

    /// What holds a Code send now, if anything does.
    pub(super) fn send_blocker(&self, cx: &gpui_kit::App) -> Option<Blocker> {
        if self.code_handoff_blocker().is_some() || (self.is_local() && self.local_code_blocker().is_some()) {
            return Some(Blocker::Service);
        }
        if self.composer.state(cx).attaching > 0 {
            return Some(Blocker::Attaching);
        }
        // A cloud session still starting queues the message behind its first instead (`cloud_view.rs`).
        if self.uploading() && self.starting_cloud().is_none() {
            return Some(Blocker::Uploading);
        }
        if matches!(&self.view, View::Code(view) if view.pending.is_some()) {
            return Some(Blocker::Starting);
        }
        None
    }

    /// Send was pressed while `blocker` holds it: the composer keeps the message and says what it waits for.
    pub(super) fn hold_send(&mut self, blocker: Blocker, queued: bool, cx: &mut Context<Self>) {
        let Some(place) = self.held_place() else {
            return;
        };
        self.code_state.held_send.hold(place, queued);
        self.composer
            .edit(cx, |composer, _| composer.note = Some(held_send::note(blocker).into()));
        cx.notify();
    }

    /// An attachment was read. A send held for it goes with it; one that failed keeps the message in the composer
    /// under the failure's note, for the person to look at first.
    pub(super) fn held_send_attached(&mut self, failed: bool, cx: &mut Context<Self>) {
        if failed {
            self.code_state.held_send.clear();
        } else {
            self.held_send_check(cx);
        }
    }

    /// Something a held send waited for may have cleared: once nothing blocks, it goes. Deferred, because the send
    /// updates this workspace.
    pub(super) fn held_send_check(&mut self, cx: &mut Context<Self>) {
        if !self.code_state.held_send.is_held() {
            return;
        }
        let place = self.held_place();
        let blocked = self.send_blocker(cx).is_some();
        match self.code_state.held_send.step(place.as_deref(), blocked) {
            held_send::Step::Idle | held_send::Step::Wait | held_send::Step::Drop => {}
            held_send::Step::Send { queued } => {
                let window = self.window_handle;
                let this = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let sent = window.update(cx, |_, window, cx| {
                        this.update(cx, |workspace, cx| {
                            workspace.composer.edit(cx, |composer, _| composer.note = None);
                            if matches!(workspace.view, View::Code(_) | View::NewCode) {
                                workspace.submit_now(!queued, window, cx);
                            }
                        })
                    });
                    if !matches!(sent, Ok(Ok(()))) {
                        eprintln!("nexus-desktop-gpui: held send: the window or workspace closed");
                    }
                });
            }
        }
    }
}
