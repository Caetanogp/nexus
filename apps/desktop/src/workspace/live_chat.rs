//! Live chat state outlives navigation. Only explicit Stop or a sign-in change cancels transport work.
use super::overlay::OverlaySlot;
use super::{Auth, COPIED_FOR, Entry, Place, View, Workspace};
use crate::attachments::Draft;
use crate::gateway::{ChatChoices, Event};
use crate::model::{Message, ModelChoice, Role, SessionSummary};
use gpui_kit::*;
use nexus_workbench::chat_queue::{Item, Outcome, Queues};
use std::collections::HashMap;

/// The turns of the open chat and of the chats kept running off screen.
#[derive(Default)]
pub(super) struct ChatTurns {
    /// The last turn id handed out. Detached chats retain their own turn ids.
    pub(super) turn: u64,
    /// The turn whose answer the open chat shows, while it is under way.
    pub(super) asking: Option<u64>,
    /// Chats whose answer goes on after the person left them, by turn.
    pub(super) detached: HashMap<u64, DetachedChat>,
    /// The panel's voice call, whose spoken turns are the chat's (`chat_voice.rs`).
    pub(super) voice: super::chat_voice::ChatVoice,
}

pub(super) struct DetachedChat {
    turn: u64,
    draft: Option<super::drafts::DetachedDraft>,
    id: Option<String>,
    title: SharedString,
    entries: Vec<Entry>,
    model: Option<ModelChoice>,
    choices: ChatChoices,
    archived: bool,
    running: bool,
    queue_key: String,
    sent: Option<(u64, Item<Draft>)>,
    edit: Option<super::chat_rewind::EditSent>,
}

pub(super) fn event_turn(event: &Event) -> Option<u64> {
    match event {
        Event::Created { turn, .. }
        | Event::Asked { turn, .. }
        | Event::Delta { turn, .. }
        | Event::WritingPage { turn }
        | Event::SearchingWeb { turn }
        | Event::Answered { turn, .. }
        | Event::AnswerFailed { turn, .. } => Some(*turn),
        _ => None,
    }
}

/// One reducer for the answer on screen and all detached answers.
pub(super) fn update_entries(entries: &mut [Entry], event: &Event, cx: &mut App) {
    match event {
        Event::Asked { question, .. } => {
            if let Some(entry) = entries.iter_mut().rev().nth(1).filter(|entry| entry.role == Role::User) {
                entry.stored = question.clone();
            }
        }
        Event::Delta { text, .. } => {
            if let Some(entry) = entries.last_mut() {
                entry.searching_web = false;
                entry.streamed.push_str(text);
                if let Some(answer) = &entry.answer {
                    answer.update(cx, |state, cx| state.push_str(text, cx));
                }
            }
        }
        Event::WritingPage { .. } => {
            if let Some(entry) = entries.last_mut() {
                entry.writing_page = true;
            }
        }
        Event::SearchingWeb { .. } => {
            if let Some(entry) = entries.last_mut() {
                entry.searching_web = true;
            }
        }
        Event::Answered {
            content, page, sources, ..
        } => {
            if let Some(entry) = entries.last_mut() {
                entry.streaming = false;
                entry.writing_page = false;
                entry.searching_web = false;
                entry.page = page.clone();
                entry.web_sources = sources.clone();
                if entry.streamed != *content {
                    if let Some(answer) = &entry.answer {
                        answer.update(cx, |state, cx| state.set_text(content, cx));
                    }
                    entry.streamed = content.clone();
                }
            }
        }
        Event::AnswerFailed { error, .. } => {
            if let Some(entry) = entries.last_mut() {
                entry.streaming = false;
                entry.writing_page = false;
                entry.searching_web = false;
                entry.error = Some(error.clone().into());
            }
        }
        _ => {}
    }
}

/// Settle the same in-flight receipt whether its chat is visible or detached.
pub(super) fn settle_receipt<P>(
    queues: &mut Queues<P>,
    sent: &mut Option<(u64, Item<P>)>,
    key: &str,
    turn: u64,
    outcome: Outcome,
) -> Option<Item<P>> {
    let unsent = sent
        .take_if(|(asked, _)| *asked == turn)
        .filter(|_| outcome != Outcome::Complete)
        .map(|(_, item)| item);
    let next = queues.settle(key, outcome);
    if let Some(item) = unsent {
        queues.update(key, |queue| queue.put_back(item));
    }
    next
}

impl Workspace {
    /// An attachment read belongs to its original entry, even when a running chat leaves the screen, or a chat left
    /// keeps its entries (`kept_chats.rs`).
    pub(super) fn edit_chat_entry<R>(
        &mut self,
        id: usize,
        cx: &mut App,
        change: impl FnOnce(&mut Entry, &mut App) -> R,
    ) -> Option<R> {
        // The open chat first, in one pass: `change` comes back when no entry there has the id.
        let found = self.open_chat.edit_entries(cx, |entries, cx| {
            match entries.iter_mut().find(|entry| entry.id == id) {
                Some(entry) => Ok(change(entry, cx)),
                None => Err(change),
            }
        });
        let change = match found {
            Ok(changed) => return Some(changed),
            Err(change) => change,
        };
        self.chat_turns
            .detached
            .values_mut()
            .flat_map(|chat| chat.entries.iter_mut())
            .chain(self.chat_open.kept.entries_mut())
            .find(|entry| entry.id == id)
            .map(|entry| change(entry, cx))
    }

    /// Move a running view into memory, keeping its request and queue alive.
    pub(super) fn detach_live_chat(&mut self, cx: &mut App) -> bool {
        if self.detach_gateway_chat() {
            return true;
        }
        let Some(turn) = self.chat_turns.asking else {
            return false;
        };
        let choices = self.chat_choices(cx);
        let queue_key = self
            .open_chat
            .head(cx)
            .id()
            .map(String::from)
            .unwrap_or_else(|| format!("pending-chat:{turn}"));
        if self.open_chat.head(cx).id().is_none() {
            self.chat_queue.queues.rename("", &queue_key);
        }
        self.chat_queue.editing = None;
        let run = DetachedChat {
            turn,
            draft: self.detach_draft(),
            id: self.open_chat.head(cx).id().map(String::from),
            title: self.open_chat.head(cx).title().clone(),
            entries: self.open_chat.take_entries(cx),
            model: self.model.clone(),
            choices,
            archived: self.open_chat.head(cx).archived(),
            running: true,
            queue_key,
            sent: self.chat_queue.sent.take(),
            edit: self.chat_edits.edit_sent.take(),
        };
        self.chat_turns.asking = None;
        self.chat_turns.detached.insert(turn, run);
        true
    }

    /// Whether chat `id` is answering now: the open chat while it asks, or one left running in the background.
    pub(super) fn chat_answering(&self, id: &str, cx: &App) -> bool {
        if self.gateway_chat_answering(id) {
            return true;
        }
        (self.chat_turns.asking.is_some() && self.open_chat.head(cx).is(id))
            || self
                .chat_turns
                .detached
                .values()
                .any(|run| run.running && run.id.as_deref() == Some(id))
    }

    /// Deleting a chat is an explicit cancellation, unlike leaving its page.
    pub(super) fn cancel_chat(&mut self, id: &str, cx: &App) {
        if self.cancel_gateway_chat(id) {
            return;
        }
        if self.open_chat.head(cx).is(id)
            && let Some(turn) = self.chat_turns.asking.take()
        {
            if let Some(account) = self.account_gateway() {
                account.stop(turn);
            }
        }
        let turns: Vec<_> = self
            .chat_turns
            .detached
            .iter()
            .filter(|(_, run)| run.id.as_deref() == Some(id))
            .map(|(turn, _)| *turn)
            .collect();
        for turn in turns {
            if let Some(account) = self.account_gateway() {
                account.stop(turn);
            }
            self.chat_turns.detached.remove(&turn);
        }
        self.chat_queue.queues.clear(id);
    }

    /// Cancel every running answer (an organization switch or a sign-out). The open chat stays on screen, so its
    /// answer ends as Stop leaves it: what streamed stays, marked as stopped, and its Thinking animation ends.
    pub(super) fn cancel_live_chats(&mut self, cx: &mut App) {
        self.revoke_gateway_chat(cx);
        if let Some(turn) = self.chat_turns.asking.take() {
            if let Some(account) = self.account_gateway() {
                account.stop(turn);
            }
            self.open_chat.edit_entries(cx, |entries, _| {
                if let Some(entry) = entries.last_mut() {
                    entry.streaming = false;
                    entry.stopped = true;
                }
            });
        }
        let account = self.account_gateway();
        for (_, run) in self.chat_turns.detached.drain() {
            if run.running
                && let Some(account) = &account
            {
                account.stop(run.turn);
            }
        }
        self.chat_queue.queues = Default::default();
        self.chat_queue.sent = None;
    }

    pub(super) fn handle_detached_chat(&mut self, event: &Event, cx: &mut Context<Self>) -> bool {
        let Some(account) = self.account_gateway() else {
            return false;
        };
        let Some(turn) = event_turn(event) else { return false };
        let Some(mut run) = self.chat_turns.detached.remove(&turn) else {
            return false;
        };
        update_entries(&mut run.entries, event, cx);
        match event {
            Event::Created { id, title, .. } => {
                self.promote_detached_draft(run.draft.take(), id, cx);
                self.chat_queue.queues.rename(&run.queue_key, id);
                run.queue_key = id.clone();
                run.id = Some(id.clone());
                run.title = title.clone().into();
                self.chat_sessions.edit(cx, |sessions| {
                    sessions.add_if_new(SessionSummary {
                        id: id.clone(),
                        title: title.clone(),
                        day: Some(crate::model::today()),
                        at_ms: Some(crate::code::now_ms()),
                    })
                });
            }
            Event::Asked { .. } => {
                run.sent = None;
                run.edit = None;
            }
            Event::Answered { .. } | Event::AnswerFailed { .. } => {
                run.running = false;
                let outcome = if matches!(event, Event::Answered { .. }) {
                    Outcome::Complete
                } else {
                    Outcome::Failed
                };
                if outcome == Outcome::Complete {
                    run.edit = None;
                }
                let next = settle_receipt(
                    &mut self.chat_queue.queues,
                    &mut run.sent,
                    &run.queue_key,
                    turn,
                    outcome,
                );
                account.list_sessions();
                if let Some(item) = next {
                    self.chat_turns.turn += 1;
                    run.turn = self.chat_turns.turn;
                    run.running = true;
                    run.entries.push(
                        Entry::user(self.open_chat.next_id(cx), item.text.clone())
                            .with_attachments(item.payload.clone()),
                    );
                    run.entries
                        .push(Entry::answer(self.open_chat.next_id(cx), "", true, cx));
                    account.ask(
                        run.turn,
                        run.id.clone(),
                        item.text.clone(),
                        run.model.as_ref().map(|model| model.id.clone()),
                        item.payload.clone(),
                        run.choices.clone(),
                    );
                    run.sent = Some((run.turn, item));
                } else if outcome == Outcome::Complete {
                    // Gateway persisted it. Reopening reads its stored metadata instead of retaining a second transcript.
                    cx.notify();
                    return true;
                }
            }
            _ => {}
        }
        self.chat_turns.detached.insert(run.turn, run);
        cx.notify();
        true
    }

    pub(super) fn resume_live_chat(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.resume_gateway_chat(id, window, cx) {
            return true;
        }
        let turn = self
            .chat_turns
            .detached
            .iter()
            .filter(|(_, run)| run.id.as_deref() == id)
            .map(|(turn, _)| *turn)
            .max();
        let Some(turn) = turn else { return false };
        let Some(run) = self.chat_turns.detached.remove(&turn) else {
            return false;
        };
        if run.id.is_none() {
            self.chat_queue.queues.rename(&run.queue_key, "");
        }
        self.open_chat.edit_head(cx, |head| {
            head.show(run.id, run.title);
            head.set_archived(run.archived);
        });
        self.open_chat.set_entries(run.entries, cx);
        self.chat_turns.asking = run.running.then_some(turn);
        self.model = run.model;
        self.choices.team = Some(run.choices.team.unwrap_or_default());
        self.choices.web_search = Some(run.choices.web_search);
        self.choices.session_web_search = Some(run.choices.web_search);
        self.chat_queue.sent = run.sent;
        self.chat_edits.edit_sent = run.edit;
        self.chat_open.loading = false;
        if !run.running {
            self.edit_not_sent(turn, window, cx);
        }
        self.scroll.scroll_to_bottom();
        self.focus_composer(window, cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn offscreen_completion_drains_only_its_queue_without_replaying_the_sent_message() {
        let mut queues = Queues::default();
        queues.enqueue("a", "first".into(), 1);
        let first = queues.update("a", |queue| queue.take()).expect("first queued item");
        let mut sent = Some((7, first));
        queues.enqueue("a", "follow-up".into(), 2);
        queues.enqueue("b", "other chat".into(), 3);
        let next =
            settle_receipt(&mut queues, &mut sent, "a", 7, Outcome::Complete).expect("follow-up sends offscreen");
        assert_eq!(next.text, "follow-up");
        assert!(sent.is_none());
        assert_eq!(
            queues.get("b").expect("other queue remains").items()[0].text,
            "other chat"
        );
    }
    #[test]
    fn an_unaccepted_hidden_send_returns_to_the_front_and_waits_for_resume() {
        let mut queues = Queues::default();
        queues.enqueue("a", "first".into(), 1);
        let first = queues.update("a", |queue| queue.take()).expect("first queued item");
        let mut sent = Some((8, first));
        queues.enqueue("a", "later".into(), 2);
        assert!(settle_receipt(&mut queues, &mut sent, "a", 8, Outcome::Failed).is_none());
        let queue = queues.get("a").expect("failed draft retained");
        assert!(queue.held());
        assert_eq!(
            queue.items().iter().map(|item| item.text.as_str()).collect::<Vec<_>>(),
            ["first", "later"]
        );
    }

    #[gpui_kit::test]
    fn detached_and_visible_answers_use_identical_stream_and_completion_rules(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut entries = vec![Entry::user(1, "question".into()), Entry::answer(2, "", true, cx)];
            update_entries(&mut entries, &Event::SearchingWeb { turn: 7 }, cx);
            assert!(entries[1].searching_web);
            update_entries(
                &mut entries,
                &Event::Delta {
                    turn: 7,
                    text: "partial".into(),
                },
                cx,
            );
            assert_eq!(entries[1].streamed, "partial");
            assert!(!entries[1].searching_web);
            update_entries(&mut entries, &Event::WritingPage { turn: 7 }, cx);
            update_entries(
                &mut entries,
                &Event::Answered {
                    turn: 7,
                    content: "stored final".into(),
                    page: None,
                    sources: Vec::new(),
                },
                cx,
            );
            assert_eq!(entries[1].streamed, "stored final");
            assert!(!entries[1].streaming);
            assert!(!entries[1].searching_web);
            assert!(!entries[1].writing_page);
        });
    }
    #[gpui_kit::test]
    fn a_failed_hidden_answer_keeps_partial_text_and_clears_activity(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut entries = vec![Entry::answer(2, "partial", true, cx)];
            update_entries(&mut entries, &Event::SearchingWeb { turn: 9 }, cx);
            update_entries(
                &mut entries,
                &Event::AnswerFailed {
                    turn: 9,
                    error: "offline".into(),
                },
                cx,
            );
            assert_eq!(entries[0].streamed, "partial");
            assert_eq!(entries[0].error.as_deref(), Some("offline"));
            assert!(!entries[0].streaming);
            assert!(!entries[0].searching_web);
        });
    }
}

impl Workspace {
    pub(super) fn reset_chat(&mut self, cx: &mut Context<Self>) {
        self.clear_chat(cx);
        self.set_view(View::Chat, cx);
    }

    /// What `reset_chat` leaves behind, without choosing the next view.
    pub(super) fn clear_chat(&mut self, cx: &mut App) {
        // The composer passes to another conversation: its rows start at rest there.
        self.composer
            .edit(cx, |composer, _| composer.owner = composer.owner.wrapping_add(1));
        let mut leaving = self.open_chat.take_entries(cx);
        self.chat_open.kept.leave(self.open_chat.head(cx).id(), &mut leaving);
        self.open_chat.set_entries(leaving, cx);
        self.chat_open.read.clear();
        self.launch_motion = Default::default();
        self.cancel_dictation();
        // A voice call in the chat ends with it (`session_voice.rs`).
        self.code_state.voice.end_chat(cx);
        self.composer.edit(cx, |composer, _| composer.note = None);
        if !self.detach_live_chat(cx) {
            self.chat_queue_leave(cx);
        }
        self.open_chat.edit_head(cx, |head| {
            head.leave();
            head.set_archived(false);
        });
        self.chat_share = None;
        // One list serves every chat: a drag or a preview from the chat that closes must not carry over.
        self.chat_list.minimap = Default::default();
        self.open_chat.clear_entries(cx);
        self.chat_edits.rewind = None;
        self.chat_edits.rewind_edit = Default::default();
        self.chat_edits.edit_sent = None;
        self.chat_open.loading = false;
        self.notice = None;
        self.suggestion = None;
        self.copied = None;
        self.overlay.close_person_menu();
        self.overlay.close_project_menu();
        self.overlay.close_session_menu();
        self.overlay.close_chat_menu();
        if self.rename.as_ref().is_some_and(|open| open.chat_title().is_some()) {
            self.rename = None;
        }
        self.overlay.close_launch_menu();
        self.reset_chat_choices();
    }

    /// Send what is in the composer.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_now(false, window, cx);
    }

    /// Send what is in the composer. While a chat answers it queues (`chat_queue.rs`); `now` (Ctrl+Enter, Cmd+Enter)
    /// sends it next at once, stopping the answer. In a running Code session, Enter queues the message for after the
    /// turn, where it can still be taken back, and `now` (Cmd+Enter) sends it into the turn: the agent reads it at its
    /// next step. Ctrl+Enter there does too ([`Workspace::submit_forced`]).
    pub(super) fn submit_now(&mut self, now: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        // Enter while a queued message is rewritten in the composer saves the rewrite (`queued_edit.rs`).
        if self.save_queued_edit(window, cx) {
            return;
        }
        self.sync_gateway_chat(window, cx);
        self.sync_draft(window, cx);
        if matches!(self.view, View::Code(_) | View::NewCode) {
            self.submit_code_as(!now, window, cx);
            return;
        }
        let prompt = self.composer.text.read(cx).value().trim().to_string();
        let prompt = nexus_workbench::diff_comment::prompt_text(self.pending_diff_comments(), &prompt);
        let chat = matches!(self.view, View::Chat);
        if (prompt.is_empty() && self.draft.is_empty())
            || self.composer.state(cx).attaching > 0
            || !chat
            || !matches!(self.auth, Auth::SignedIn)
        {
            return;
        }
        if let Some(problem) = crate::attachments::chat_problem(&self.draft) {
            self.composer
                .edit(cx, |composer, _| composer.note = Some(problem.into()));
            cx.notify();
            return;
        }
        // A used-up budget holds the message: its line says why, and it sends once the budget is raised.
        if self.hold_for_limit(cx) {
            cx.notify();
            return;
        }
        if !self.ensure_gateway_execution(cx) {
            self.composer.edit(cx, |composer, _| {
                composer.note = Some("Wait for the current account to finish loading before sending.".into())
            });
            cx.notify();
            return;
        }
        let submitted = self.gateway_draft_submission(cx);
        let refused = submitted.clone();
        self.cancel_dictation();
        self.composer.edit(cx, |composer, _| composer.note = None);
        self.composer
            .text
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.composer.edit(cx, |composer, _| composer.empty = true);
        let attachments = std::mem::take(&mut self.draft);
        self.draft_submitted(submitted, window, cx);
        let accepted = if self.chat_busy() {
            self.try_enqueue_chat(prompt, attachments, now, window, cx)
        } else {
            self.try_ask(prompt, attachments, cx)
        };
        if accepted {
            self.replace_diff_comments(Vec::new(), cx);
        } else {
            self.draft_refused(refused, window, cx);
        }
    }

    pub(super) fn ask(&mut self, prompt: String, attachments: crate::attachments::Draft, cx: &mut Context<Self>) {
        let _ = self.try_ask(prompt, attachments, cx);
    }

    pub(super) fn try_ask(
        &mut self,
        prompt: String,
        attachments: crate::attachments::Draft,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(turn) = self.next_gateway_turn(cx) else {
            return false;
        };
        self.chat_open.read.mutated(self.open_chat.head(cx).id());
        self.chat_open.kept.mutated();
        self.begin_launch_motion(cx);
        self.chat_turns.turn = turn;
        self.chat_turns.asking = Some(turn);
        self.notice = None;
        self.suggestion = None;
        self.open_chat.push_new(cx, |id, _| {
            Entry::user(id, prompt.clone())
                .with_attachments(attachments.clone())
                .arriving()
        });
        self.open_chat
            .push_new(cx, |id, cx| Entry::answer(id, "", true, cx).arriving());
        let accepted = self.launch_gateway_chat(prompt, attachments, cx);
        if !accepted {
            self.mark_gateway_revoked(cx);
        }
        // A question sent is always followed, wherever the reader was.
        self.scroll.scroll_to_bottom();
        cx.notify();
        accepted
    }

    /// Stop the answer where it is. What streamed stays, marked as stopped.
    pub(super) fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() || (self.chat_run.binding.is_some() && !self.chat_binding_current(cx)) {
            return;
        }
        // In a sub-agent's view, Stop is that agent's.
        if self.stop_focused_agent(cx) {
            return;
        }
        if let View::Code(view) = &self.view
            && self.code_running()
            && let Some(runs) = self.runs(&view.id)
        {
            runs.interrupt(view.id.clone());
            return;
        }
        if self.stop_gateway_chat(window, cx) {
            return;
        }
        let Some(turn) = self.chat_turns.asking.take() else {
            return;
        };
        if let Some(account) = self.account_gateway() {
            account.stop(turn);
            // Gateway made the session, and maybe stored part of the answer.
            account.list_sessions();
        }
        self.open_chat.edit_entries(cx, |entries, _| {
            if let Some(entry) = entries.last_mut() {
                entry.streaming = false;
                entry.stopped = true;
            }
        });
        // An edit stopped before Gateway stored it goes back to the composer, as the Nexus app's.
        self.edit_not_sent(turn, window, cx);
        // The queue holds, or sends the message asked for with Send now.
        self.chat_answer_ended(turn, nexus_workbench::chat_queue::Outcome::Stopped, cx);
        // A spoken turn hears that its answer stopped (`session_voice.rs`).
        super::session_voice::follow_chat(self, cx);
        cx.notify();
    }

    /// Entries for a chat's stored messages, each with a new id.
    pub(super) fn entries_from(&mut self, messages: Vec<Message>, cx: &mut Context<Self>) -> Vec<Entry> {
        messages
            .into_iter()
            .map(|message| {
                let mut entry = Entry::from_message(self.open_chat.next_id(cx), message, cx);
                self.restore_chat_attachments(&mut entry, cx);
                entry
            })
            .collect()
    }

    /// Ask the question of a failed answer again, in place of both.
    pub(super) fn retry(&mut self, cx: &mut Context<Self>) {
        if self.chat_turns.asking.is_some() || self.open_chat.entries(cx).len() < 2 {
            return;
        }
        if !self.ensure_gateway_execution(cx) {
            return;
        }
        let asked = &self.open_chat.entries(cx)[self.open_chat.entries(cx).len() - 2];
        if !asked.attachment_load.ready() {
            self.notice = Some(
                "Wait for this message's attachments to load, or use Retry attachments before asking again.".into(),
            );
            cx.notify();
            return;
        }
        let (question, attachments) = (asked.text.to_string(), asked.attachments.clone());
        let kept = self.open_chat.entries(cx).len() - 2;
        self.open_chat.truncate(kept, cx);
        self.ask(question, attachments, cx);
    }

    pub(super) fn copy(&mut self, entry_id: usize, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(entry_id);
        self._copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.copied == Some(entry_id) {
                    this.copied = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        self.returns.clear();
        self.journal.explicit = true;
        self.cancel_navigation_restore();
        // A project's "+" sets where the chat goes after this (`sidebar_groups.rs`); any other start goes to Recent.
        self.groups.pending = None;
        if !matches!(self.view, View::Chat) || self.open_chat.head(cx).id().is_some() {
            self.visit(Place::Chat(None), cx);
        }
        self.reset_chat(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Register the dispatch before the UI can consume any queued reply.
    pub(super) fn read_chat(&mut self, id: String) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let replace = self.chat_open.loading || self.chat_open.read.replacing(&id);
        let Some(read) = account_gateway.open_session(id.clone()) else {
            return;
        };
        self.chat_open.read.dispatched(id, read, replace);
    }

    pub(super) fn open(&mut self, session: &SessionSummary, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        if matches!(self.view, View::Chat) && self.open_chat.head(cx).is(&session.id) {
            // Already open, perhaps under a project page: the page gives way (`uncover_main_area`).
            if self.uncover_main_area() {
                cx.notify();
            }
            return;
        }
        self.visit(Place::Chat(Some(session.clone())), cx);
        self.reset_chat(cx);
        self.moving = None;
        self.open_chat.edit_head(cx, |head| {
            head.show(Some(session.id.clone()), session.title.clone().into())
        });
        self.chat_open.loading = true;
        if self.resume_live_chat(Some(&session.id), window, cx) {
            return;
        }
        self.read_chat(session.id.clone());
        self.focus_composer(window, cx);
        cx.notify();
    }
}
