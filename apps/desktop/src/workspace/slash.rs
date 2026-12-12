//! The slash menu of a Code session's composer, as the Nexus app's (its slash commands and slash menu, and
//! Nexus UI's composer styles, `.wb-slash`): a "/" and a word at the start of the message lists
//! the commands that match it, Nexus's own first ("Commands") and then the agent's ("Skills"). Further into the message,
//! a "/word" at the caret lists the agent's commands only: Nexus's run only as a whole message. Up and Down move, Enter
//! or Tab or a click puts "/name " in place of the word, Esc closes the menu for that text.
//!
//! The agent's names are what Claude Code reported when it started (its `commands` event, kept in the session's log):
//! a session whose agent has not started yet borrows the list from the latest session of the same agent in its project
//! on this computer, else in any project here (`recent_sources`), so its skills show before the first message. It reads
//! that list again at each new "/" (`slash_recent.rs`), so a skill added while the app runs shows too. Codex reports
//! none.
//!
//! Nexus commands run local controls or typed session commands. Side chats remain separate work. `/name <name>` sets the
//! open session's unique name through the same update as the store's other session changes, `/name --clear` clears it
//! and `/name` alone shows it. `/rename` is the same command: it replaces Claude Code's own `/rename`, which the menu
//! no longer lists (`REPLACED`).

use crate::workspace::overlay::OverlaySlot;
use std::cell::RefCell;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::api::UpdateArgs;
use nexus_workbench::event::SessionAgent;

use super::code_dock::Menu;
use super::new_code::LaunchMenu;
use super::settings_view::SettingsSection;
use super::side_pane::Tool;
use super::slash_recent::{self, RecentKey};
use super::{View, Workspace};
use crate::code::CodeProject;
use crate::palette::Palette;

// Declared here, not in `workspace/mod.rs`.
#[path = "mention.rs"]
pub(super) mod mention;
pub(super) use crate::models::slash::{
    Action, QueuedCommand, SlashAt, SlashCommand, Submission, enqueue, match_commands, palette_commands, rows_for,
    session_rules, slash_at, slash_commands, slash_query, submission,
};
use crate::models::slash::{UI_COMMANDS, no_session};
use mention::MentionState;
pub(super) use nexus_desktop_composer::menu::{Glyph, MenuLook, MenuRow, menu_row_child, render_menu};

/// What `/context` says: the share of the window the session uses, as the top bar's meter reads it.
pub(super) fn context_note(context: Option<(u64, u64)>) -> String {
    match context.filter(|(_, window)| *window > 0) {
        Some((tokens, window)) => {
            let percent =
                super::code_title::code_meter::share(Some((tokens, window))).map_or(0, |(_, percent)| percent);
            format!(
                "Context: {percent}% used ({} of {} tokens).",
                crate::ui::format::compact_caps(tokens),
                crate::ui::format::compact_caps(window)
            )
        }
        None => "This agent doesn't report context use.".into(),
    }
}

/// The menu's state between frames.
#[derive(Default)]
pub(super) struct SlashState {
    /// The highlighted row, for `query`: another query starts again at the top.
    active: usize,
    query: String,
    /// The composer's text when Esc closed the menu: it stays closed until the text changes (then this clears, so
    /// typing the same text again opens it).
    dismissed: RefCell<Option<String>>,
    scroll: ScrollHandle,
    /// The "@" and "#" menu (`mention.rs`), which shares this one's popup.
    pub(super) mention: MentionState,
    /// The agent's commands a session that has not started borrows (`recent_sources`).
    recent: Recent,
}

/// The commands borrowed for one project and agent, read again at each new "/" typed (`slash_recent.rs`).
#[derive(Default)]
struct Recent {
    key: Option<RecentKey>,
    commands: Option<Vec<String>>,
    /// The composer had a "/" at its last edit: the next "/" after it loses them reads again.
    typed: bool,
    /// Keeps the read alive: dropping it cancels the read.
    _read: Option<Task<()>>,
}

/// The sessions whose reported commands a new session in `project` with `agent` borrows, the best first: the
/// project's, then any other project's on this computer (Claude Code's user skills and plugins are the same in each),
/// the latest first. A server's project borrows none: its skills are the server's.
fn recent_sources(projects: &[CodeProject], project: Option<&str>, agent: SessionAgent) -> Vec<String> {
    if projects
        .iter()
        .any(|p| Some(p.id.as_str()) == project && p.machine.is_some())
    {
        return Vec::new();
    }
    let mut sessions: Vec<(bool, i64, &str)> = projects
        .iter()
        .filter(|p| p.machine.is_none())
        .flat_map(|p| p.sessions.iter().map(move |s| (Some(p.id.as_str()) == project, s)))
        .filter(|(_, s)| s.agent == agent && s.machine.is_none())
        .map(|(own, s)| (own, s.updated_at, s.id.as_str()))
        .collect();
    sessions.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    sessions.into_iter().map(|(_, _, id)| id.to_string()).collect()
}

impl SlashState {
    /// The "/" word at `caret` in `text`, unless a selection covers it or Esc closed the menu for this text. Any other
    /// text clears the Esc, so typing the same text again opens the menu.
    pub(super) fn word(&self, text: &str, caret: usize, selected: bool) -> Option<SlashAt> {
        if selected {
            return None;
        }
        let mut dismissed = self.dismissed.borrow_mut();
        match dismissed.as_deref() {
            Some(closed) if closed == text => return None,
            Some(_) => *dismissed = None,
            None => {}
        }
        drop(dismissed);
        slash_at(text, caret)
    }

    /// The highlighted row for `query`: another query starts again at the top.
    pub(super) fn active_for(&self, query: &str, rows: usize) -> usize {
        if self.query == query {
            self.active.min(rows.saturating_sub(1))
        } else {
            0
        }
    }

    /// Up or Down: the next row, wrapping, scrolled into view.
    pub(super) fn step(&mut self, query: String, rows: &[SlashCommand], down: bool) {
        let active = self.active_for(&query, rows.len());
        self.active = if down {
            (active + 1) % rows.len()
        } else {
            (active + rows.len() - 1) % rows.len()
        };
        self.query = query;
        let child = menu_row_child(rows.iter().map(|row| row.action.is_some()), self.active);
        self.scroll.scroll_to_item(child);
    }

    /// Esc: the menu stays closed while the text is `text`.
    pub(super) fn dismiss(&self, text: String) {
        *self.dismissed.borrow_mut() = Some(text);
    }

    /// A pick filled the word: the next menu starts at the top.
    pub(super) fn picked(&mut self) {
        self.active = 0;
    }

    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }
}

/// The slash menu's rows as the popup draws them: "Commands" then "Skills", each "/name" and its hint (or why it can't
/// run, dimmed).
pub(super) fn menu_rows(rows: &[SlashCommand]) -> Vec<MenuRow> {
    rows.iter()
        .map(|row| {
            let command = row.action.is_some();
            MenuRow {
                group: if command { "Commands" } else { "Skills" },
                icon: if command {
                    Lucide::SquareTerminal
                } else {
                    Lucide::Sparkles
                }
                .into(),
                name: format!("/{}", row.name).into(),
                hint: row.reason.map_or(row.hint.clone(), str::to_string).into(),
                dim: row.reason.is_some(),
                ..Default::default()
            }
        })
        .collect()
}

impl Workspace {
    /// The commands the composer on screen offers: the open session's agent's, or the new session's.
    fn slash_list(&self) -> Vec<SlashCommand> {
        match &self.view {
            View::Code(view) if !view.is_draft() => {
                let agent = self
                    .code_session()
                    .map_or(SessionAgent::Claude, |session| session.agent);
                let mut commands = slash_commands(agent, view.commands.as_deref(), self.code_running());
                session_rules(
                    &mut commands,
                    self.code_session().is_some_and(|session| session.compact),
                );
                commands
            }
            View::Code(_) | View::NewCode => {
                let key = (self.code_form.project.clone(), self.code_form.agent);
                let recent = &self.slash.recent;
                let borrowed = (recent.key.as_ref() == Some(&key))
                    .then_some(recent.commands.as_deref())
                    .flatten();
                let mut commands = slash_commands(self.code_form.agent, borrowed, false);
                for command in &mut commands {
                    if matches!(
                        command.action,
                        Some(Action::Compact | Action::Context | Action::Clear | Action::Restart | Action::Name)
                    ) {
                        command.reason = Some("Start a session first.");
                    }
                }
                no_session(commands)
            }
            _ => Vec::new(),
        }
    }

    /// The menu's query and rows while it is open: a Code composer, focused, holding "/word", not dismissed, with
    /// something matching.
    pub(super) fn slash_matches(&self, cx: &App) -> Option<(String, Vec<SlashCommand>)> {
        let (slash, rows) = self.slash_rows(cx)?;
        Some((slash.at.query, rows))
    }

    /// The "/" word at the caret and the rows for it. Inside a message the rows are the agent's commands only, and none
    /// is refused: the word goes to the agent as text, not as a command.
    fn slash_rows(&self, cx: &App) -> Option<(SlashAt, Vec<SlashCommand>)> {
        if !self.composer.state(cx).focused || !matches!(self.view, View::Code(_) | View::NewCode) {
            return None;
        }
        let composer = self.composer.text.read(cx);
        let slash = self.slash.word(
            &composer.value(),
            composer.cursor(),
            !composer.selected_range().is_empty(),
        )?;
        let rows = rows_for(&slash, self.slash_list());
        (!rows.is_empty()).then_some((slash, rows))
    }

    /// A "/" typed in a session that has not started: read the commands it borrows (`recent_sources`) away from the UI
    /// thread, at each new "/" (`slash_recent::refresh`), so skills added since the last read show. The composer draws
    /// again when they land.
    pub(super) fn slash_recent_typed(&mut self, cx: &mut Context<Self>) {
        let fresh = match &self.view {
            View::NewCode => true,
            View::Code(view) => view.is_draft(),
            _ => false,
        };
        let typed = fresh && self.composer.text.read(cx).value().contains('/');
        let was_typed = std::mem::replace(&mut self.slash.recent.typed, typed);
        let key = (self.code_form.project.clone(), self.code_form.agent);
        let clear = match slash_recent::refresh(self.slash.recent.key.as_ref(), &key, was_typed, typed) {
            slash_recent::Refresh::Keep => return,
            slash_recent::Refresh::Read { clear } => clear,
        };
        let Some(reader) = self.code.as_ref().map(crate::code::CodeStore::reader) else {
            return;
        };
        let (project, agent) = key.clone();
        let read = cx.background_executor().spawn(async move {
            let projects = reader.overview().0.unwrap_or_default();
            // ponytail: at most 8 log reads; a person whose last 8 sessions never started sees Nexus's commands only.
            recent_sources(&projects, project.as_deref(), agent)
                .iter()
                .take(8)
                .find_map(|id| reader.commands(id))
        });
        let read = cx.spawn(async move |this, cx| {
            let commands = read.await;
            let _ = this.update(cx, |this, cx| {
                this.slash.recent.commands = commands;
                this.composer.edit(cx, |_, cx| cx.notify());
            });
        });
        let recent = &mut self.slash.recent;
        if clear {
            recent.commands = None;
        }
        recent.key = Some(key);
        recent._read = Some(read);
    }

    fn slash_active(&self, query: &str, rows: usize) -> usize {
        self.slash.active_for(query, rows)
    }

    /// Up or Down while the menu is open: the next row, wrapping. False when it is closed (the key keeps its meaning).
    pub(super) fn slash_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some((query, rows)) = self.slash_matches(cx) else {
            return false;
        };
        self.slash.step(query, &rows, down);
        cx.notify();
        true
    }

    /// Esc while the menu is open: it closes for this text.
    pub(super) fn slash_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.slash_matches(cx).is_none() {
            return false;
        }
        self.slash.dismiss(self.composer.text.read(cx).value().to_string());
        cx.notify();
        true
    }

    /// Enter or Tab while the menu is open: the highlighted command goes in the composer. Enter on a command already
    /// typed in full sends it instead (`menuKeyAction`), so it is false then.
    pub(super) fn slash_complete_active(&mut self, enter: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((query, rows)) = self.slash_matches(cx) else {
            return false;
        };
        let command = rows[self.slash_active(&query, rows.len())].clone();
        if enter && command.name.to_lowercase() == query {
            return false;
        }
        self.slash_complete(&command, window, cx);
        true
    }

    /// Put "/name " in place of the "/" word at the caret, or say why the command can't run.
    fn slash_complete(&mut self, command: &SlashCommand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(reason) = command.reason {
            self.composer
                .edit(cx, |composer, _| composer.note = Some(reason.into()));
            cx.notify();
            return;
        }
        let Some((slash, _)) = self.slash_rows(cx) else {
            return;
        };
        mention::put_token(
            &self.composer.text,
            &slash.at,
            &format!("/{}", command.name),
            window,
            cx,
        );
        self.composer.edit(cx, |composer, _| composer.empty = false);
        self.slash.picked();
        cx.notify();
    }

    /// A message that names a Nexus command opens its control instead of going to the agent; a disabled command says
    /// why. True when the message was taken here.
    pub(super) fn slash_submit(&mut self, prompt: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(question) = super::side_chat::side_question(prompt) {
            if !matches!(self.view, View::Code(_)) {
                self.composer
                    .edit(cx, |composer, _| composer.note = Some("Start a session first.".into()));
                cx.notify();
            } else {
                self.create_side_chat((!question.is_empty()).then(|| question.to_string()), window, cx);
            }
            return true;
        }
        match submission(prompt, &self.slash_list()) {
            Submission::Text => false,
            Submission::Refused(reason) => {
                self.composer
                    .edit(cx, |composer, _| composer.note = Some(reason.into()));
                cx.notify();
                true
            }
            Submission::Compact(instructions) => {
                // The agent's own refusal: Codex's names Codex. Nexus and agy never reach here, because their
                // /compact is refused above until they report compaction.
                let refusal = self.code_session().and_then(|session| {
                    nexus_workbench::harness::harness(session.agent)
                        .session_features()
                        .compact_instructions_refusal
                });
                if let Some(refusal) = refusal {
                    self.composer
                        .edit(cx, |composer, _| composer.note = Some(refusal.into()));
                } else {
                    self.composer
                        .text
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    self.composer.edit(cx, |composer, _| composer.empty = true);
                    if self.turn_busy() {
                        self.queue_command(Action::Compact, Some(instructions), cx);
                    } else {
                        self.session_command(Action::Compact, Some(instructions), cx);
                    }
                }
                cx.notify();
                true
            }
            Submission::Name(name) => {
                self.composer
                    .text
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.composer.edit(cx, |composer, _| composer.empty = true);
                self.composer.edit(cx, |composer, _| composer.note = None);
                self.name_session(name, cx);
                true
            }
            Submission::Action(action) => {
                self.composer
                    .text
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.composer.edit(cx, |composer, _| composer.empty = true);
                self.composer.edit(cx, |composer, _| composer.note = None);
                self.run_slash_action(action, window, cx);
                true
            }
        }
    }

    pub(super) fn run_slash_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_slash_popups(cx);
        let session = matches!(self.view, View::Code(_));
        if session && action.waits_for_turn() && self.turn_busy() {
            self.queue_command(action, None, cx);
            return;
        }
        match action {
            Action::Browser => self.pick_tool(Tool::Browser, window, cx),
            Action::Terminal => self.pick_tool(Tool::Terminal, window, cx),
            Action::Status => self.show_connection(window, cx),
            Action::Model if session => self.open_dock_menu(Menu::Model, window, cx),
            Action::Effort if session => self.open_dock_menu(Menu::Effort, window, cx),
            Action::Permissions if session => self.open_dock_menu(Menu::Mode, window, cx),
            Action::Model => self.open_launch_menu(LaunchMenu::Model, window, cx),
            Action::Effort | Action::Permissions => self.open_launch_menu(LaunchMenu::Model, window, cx),
            Action::Mcp => self.open_settings(SettingsSection::Page(crate::pages::PageId::Mcp), window, cx),
            Action::Help => self.open_settings(SettingsSection::Shortcuts, window, cx),
            Action::SideChat => self.create_side_chat(None, window, cx),
            Action::Compact | Action::Restart => self.session_command(action, None, cx),
            Action::Context => {
                self.composer.set_note(
                    Some(match self.code_session() {
                        Some(session) => context_note(session.context).into(),
                        None => "Start a session first.".into(),
                    }),
                    cx,
                );
                cx.notify();
            }
            Action::Clear => self.clear_conversation(window, cx),
            Action::Name => {
                self.composer.set_note(
                    Some(match self.code_session() {
                        Some(session) => name_note(session.name.as_deref()).into(),
                        None => "Start a session first.".into(),
                    }),
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// `/name <name>`, or "" to clear it, through `change_session`: a refused name (taken, or not a name) comes back
    /// as the runner's error under the composer, and the store keeps the old name.
    fn name_session(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(session) = self.code_session() else {
            self.composer
                .edit(cx, |composer, _| composer.note = Some("Start a session first.".into()));
            cx.notify();
            return;
        };
        let thread_id = session.id.clone();
        self.change_session(
            UpdateArgs {
                thread_id,
                name: Some(name),
                ..UpdateArgs::default()
            },
            cx,
        );
    }

    /// The open session's turn is not over: it runs, or it waits for the person's answer.
    pub(super) fn turn_busy(&self) -> bool {
        self.code_running()
            || self
                .code_session()
                .is_some_and(|session| session.status == crate::code::Status::NeedsYou)
    }

    /// Put `action` in the open session's queue: it runs when the turn ends (`run_due_command`).
    fn queue_command(&mut self, action: Action, instructions: Option<String>, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else {
            return;
        };
        enqueue(&mut view.dock.commands, action, instructions);
        self.composer.set_note(None, cx);
        cx.notify();
    }

    /// The X on a queued command's row: it leaves the queue and never runs.
    pub(super) fn take_back_command(&mut self, id: u64, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            view.dock.commands.retain(|command| command.id != id);
        }
        cx.notify();
    }

    /// Whether the open session's queue holds a command whose turn has ended.
    pub(super) fn command_due(&self) -> bool {
        matches!(&self.view, View::Code(view) if !view.dock.commands.is_empty()) && !self.turn_busy()
    }

    /// The turn ended: the first queued command runs. One at a time, so a `/compact` that starts work holds the rest
    /// until it ends too.
    pub(super) fn run_due_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.command_due() {
            return;
        }
        let View::Code(view) = &mut self.view else {
            return;
        };
        let command = view.dock.commands.remove(0);
        match (command.action, command.instructions) {
            (Action::Compact, Some(instructions)) => self.session_command(Action::Compact, Some(instructions), cx),
            (action, _) => self.run_slash_action(action, window, cx),
        }
        // The next waits its own check: it runs now unless this one started a turn.
        self.settle_due_command(cx);
        cx.notify();
    }

    /// A turn that ended with commands queued runs the first after this update. A turn ends when the Code list's read
    /// lands (`refresh_code_overview`), which calls this; so does each command that runs.
    pub(super) fn settle_due_command(&mut self, cx: &mut Context<Self>) {
        if !self.command_due() {
            return;
        }
        let this = cx.entity().downgrade();
        let window = self.window_handle;
        cx.defer(move |cx| {
            let ran = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.run_due_command(window, cx))
            });
            if let Err(error) = ran.and_then(|ran| ran) {
                eprintln!("nexus-desktop-gpui: queued command: {error}");
            }
        });
    }

    /// `/clear`: the new session form on the open session's project, with its agent, model, effort and mode. The old
    /// session stays as it is; the new one starts with the next message.
    fn clear_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.code_session() else {
            self.composer.set_note(Some("Start a session first.".into()), cx);
            cx.notify();
            return;
        };
        let (project, agent, model, effort, mode) = (
            session.project_id.clone(),
            session.agent,
            session.model.clone(),
            session.effort,
            session.mode,
        );
        self.open_new_code_in(project, window, cx);
        self.code_form.take_agent(agent);
        self.code_form.model = model;
        self.code_form.effort = effort;
        self.code_form.mode = mode;
        cx.notify();
    }

    /// A stale model popup must not take Enter or arrows from a slash command in the composer.
    pub(super) fn prepare_slash_key(&mut self, window: &Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Code(_) | View::NewCode)
            && self.composer.text.focus_handle(cx).is_focused(window)
            && {
                let composer = self.composer.text.read(cx);
                slash_at(&composer.value(), composer.cursor()).is_some()
            }
        {
            self.dismiss_slash_popups(cx);
        }
    }

    fn dismiss_slash_popups(&mut self, cx: &mut Context<Self>) {
        let changed = self.overlay.launch_menu().is_some();
        self.overlay.close_launch_menu();
        self.close_dock_menu(cx);
        if changed {
            cx.notify();
        }
    }

    /// Slash and palette commands use the same validated local/service/server API.
    pub(super) fn session_command(&mut self, action: Action, instructions: Option<String>, cx: &mut Context<Self>) {
        let Some(session) = self.code_session() else {
            self.composer
                .edit(cx, |composer, _| composer.note = Some("Start a session first.".into()));
            cx.notify();
            return;
        };
        if action == Action::Compact && (self.code_running() || !session.compact) {
            self.composer.set_note(
                Some("Wait for the turn to finish and resume an agent with compaction support.".into()),
                cx,
            );
            cx.notify();
            return;
        }
        let id = session.id.clone();
        let Some(runs) = self.runs(&id) else {
            self.refuse_read_only(cx);
            cx.notify();
            return;
        };
        let compact = action == Action::Compact;
        // One compaction at a time per session: Try again must not send a second command.
        if compact
            && !self
                .compaction_of(&id)
                .is_some_and(|state| state.begin(instructions.clone()))
        {
            return;
        }
        let read = if compact {
            runs.call(
                "wb_compact",
                serde_json::json!({"threadId": id, "instructions": instructions}),
            )
        } else {
            runs.call("wb_stop", serde_json::json!({"threadId": id, "restart": true}))
        };
        cx.spawn(async move |this, cx| {
            let result = read
                .await
                .unwrap_or_else(|_| Err("The command's answer was lost.".into()));
            let _ = this.update(cx, |this, cx| {
                // A failed compaction is the transcript's notice (`compaction.rs`), not the composer's note.
                let error = if compact {
                    if let Some(state) = this.compaction_of(&id) {
                        state.finish(result.map(|_| ()));
                    }
                    cx.notify();
                    None
                } else {
                    result.err()
                };
                if this.code_session().is_some_and(|session| session.id == id) {
                    let note = error.map(Into::into);
                    this.composer.edit(cx, |composer, _| composer.note = note);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The `/compact` state of the open code session `id`.
    fn compaction_of(&mut self, id: &str) -> Option<&mut super::compaction::State> {
        match &mut self.view {
            View::Code(view) if view.id == id => Some(&mut view.compaction),
            _ => None,
        }
    }

    /// The failed-compaction notice for the end of the open session's transcript.
    pub(super) fn compaction_failed_line(
        &self,
        view: &super::code_view::CodeView,
        cx: &mut Context<Self>,
    ) -> Option<crate::setup::SetupLine> {
        let detail = view.compaction.failure()?;
        let (again, away) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (id, gone) = (view.id.clone(), view.id.clone());
        let retry = crate::setup::Fix::act(move |_, cx| {
            let sent = again.update(cx, |this, cx| {
                // Try again: the same instructions, once. Nothing goes out while a compaction runs.
                let retry = this.compaction_of(&id).and_then(|state| state.retry_with());
                if let Some(instructions) = retry {
                    this.session_command(Action::Compact, instructions, cx);
                }
            });
            if let Err(error) = sent {
                eprintln!("nexus-desktop-gpui: compact again: {error}");
            }
        });
        let dismiss = crate::setup::Fix::act(move |_, cx| {
            let done = away.update(cx, |this, cx| {
                if let Some(state) = this.compaction_of(&gone) {
                    state.clear();
                }
                cx.notify();
            });
            if let Err(error) = done {
                eprintln!("nexus-desktop-gpui: dismiss the compaction notice: {error}");
            }
        });
        Some(super::compaction::failed_line(detail, retry, Some(dismiss)))
    }

    fn open_launch_menu(&mut self, menu: LaunchMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.launch_menu() != Some(menu) {
            self.toggle_launch_menu(menu, window, cx);
        }
    }

    /// The slash menu: "Commands" then "Skills", each row "/name" and its hint (or why it can't run, dimmed).
    pub(super) fn render_slash_menu(
        &self,
        below: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.slash_matches(cx);
        let shown = open
            .as_ref()
            .map(|(query, rows)| (menu_rows(rows), self.slash_active(query, rows.len())));
        // A closed menu leaves with the rows it showed last (`motion::presence_of`); it takes no picks then.
        let (phase, (menu_rows, active)) = crate::motion::presence_of("slash-menu", shown, cx)?;
        let rows = open.map(|(_, rows)| rows).unwrap_or_default();
        Some(render_menu(
            "slash-menu",
            &self.slash.scroll,
            menu_rows,
            active,
            below,
            phase,
            palette,
            MenuLook::SLASH,
            move |this: &mut Workspace, ix, window, cx| {
                if let Some(picked) = rows.get(ix) {
                    this.slash_complete(picked, window, cx);
                }
            },
            cx,
        ))
    }
}

/// What `/name` alone says under the composer.
pub(super) fn name_note(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("This session is named {name}."),
        None => "This session has no name. Type /name and a name to give it one.".into(),
    }
}

#[cfg(test)]
#[path = "slash_trigger_tests.rs"]
mod trigger_tests;

#[cfg(test)]
mod tests {
    use super::{
        Action, Submission, context_note, enqueue, match_commands, name_note, recent_sources, session_rules, slash_at,
        slash_commands, slash_query, submission,
    };
    use crate::code::{CodeProject, CodeSession};
    use crate::workspace::overlay::{Overlay, OverlaySlot};
    use nexus_workbench::event::SessionAgent;

    fn session(id: &str, agent: &str, updated: i64) -> CodeSession {
        let summary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "title": id, "agent": agent, "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
            "nexusSessions": [], "contextTokens": null, "contextWindow": null,
            "createdAt": 0, "updatedAt": updated, "archived": false
        }))
        .unwrap();
        CodeSession::of(summary)
    }

    fn project(id: &str, machine: Option<&str>, sessions: Vec<CodeSession>) -> CodeProject {
        CodeProject {
            id: id.into(),
            name: id.into(),
            branch: None,
            pinned: false,
            remotes: vec![],
            machine: machine.map(String::from),
            added_at: 0,
            empty_workspace: false,
            sessions,
        }
    }

    #[test]
    fn a_new_session_borrows_the_project_s_latest_commands_then_any_project_s() {
        let projects = vec![
            project(
                "a",
                None,
                vec![session("a-old", "claude", 1), session("a-new", "claude", 5)],
            ),
            project(
                "b",
                None,
                vec![session("b-newest", "claude", 9), session("b-codex", "codex", 10)],
            ),
            project("srv", Some("m1"), vec![session("srv-1", "claude", 20)]),
        ];
        let sources = |project| recent_sources(&projects, project, SessionAgent::Claude);
        // Its own project's sessions first, the latest first; then the rest of this computer's; never a server's,
        // never another agent's.
        assert_eq!(sources(Some("a")), ["a-new", "a-old", "b-newest"]);
        // A project with no session of its own, or none picked, borrows from the others.
        assert_eq!(sources(Some("empty")), ["b-newest", "a-new", "a-old"]);
        assert_eq!(sources(None), ["b-newest", "a-new", "a-old"]);
        // A server's project borrows nothing: its skills are the server's.
        assert!(sources(Some("srv")).is_empty());
        assert_eq!(recent_sources(&projects, Some("b"), SessionAgent::Codex), ["b-codex"]);
        assert!(recent_sources(&[], Some("a"), SessionAgent::Claude).is_empty());
    }

    #[test]
    fn context_clear_and_compact_wait_for_the_turn_and_pickers_do_not() {
        let waits: Vec<Action> = super::UI_COMMANDS
            .iter()
            .map(|(action, ..)| *action)
            .filter(|action| action.waits_for_turn())
            .collect();
        assert_eq!(waits, [Action::Compact, Action::Context, Action::Clear]);
        // A running turn refuses none of them; only a missing compaction refuses /compact.
        let mut commands = slash_commands(SessionAgent::Claude, None, true);
        session_rules(&mut commands, true);
        for text in ["/compact", "/context", "/clear"] {
            assert!(matches!(submission(text, &commands), Submission::Action(a) if a.waits_for_turn()));
        }
        session_rules(&mut commands, false);
        assert!(matches!(submission("/compact", &commands), Submission::Refused(r) if r.contains("compaction")));
        assert_eq!(submission("/context", &commands), Submission::Action(Action::Context));
        assert!(matches!(submission("/clear now", &commands), Submission::Refused(_)));
    }

    #[test]
    fn context_says_the_share_used_or_that_the_agent_reports_none() {
        assert_eq!(
            context_note(Some((76_000, 200_000))),
            "Context: 38% used (76K of 200K tokens)."
        );
        assert_eq!(context_note(None), "This agent doesn't report context use.");
        assert_eq!(context_note(Some((10, 0))), "This agent doesn't report context use.");
    }

    #[test]
    fn a_queued_command_gets_the_next_id_and_reads_as_typed() {
        let mut queue = Vec::new();
        enqueue(&mut queue, Action::Context, None);
        enqueue(&mut queue, Action::Compact, Some("keep the tests".into()));
        queue.remove(0);
        enqueue(&mut queue, Action::Clear, None);
        let rows: Vec<(u64, String)> = queue.iter().map(|command| (command.id, command.line())).collect();
        assert_eq!(rows, [(1, "/compact keep the tests".into()), (2, "/clear".into())]);
    }

    /// The queue item's transitions in a workspace: typed during a turn it is queued; X removes it; when the turn
    /// ends the first runs and leaves the queue (done), one at a time. `/model` opens its picker at once.
    #[gpui_kit::test]
    fn commands_typed_during_a_turn_queue_and_run_when_it_ends(cx: &mut gpui_kit::TestAppContext) {
        use crate::code::{CodeProject, CodeSession, Status};
        use crate::workspace::{View, Workspace, code_dock::Menu, code_view::CodeView, machine_source::MachineSource};
        use std::sync::Arc;

        let _agents = crate::code_run::fixture_agents(Vec::new());
        cx.update(gpui_kit::init);
        let (gateway, _events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            )
        });
        let lines = |workspace: &Workspace| -> Vec<String> {
            match &workspace.view {
                View::Code(view) => view.dock.commands.iter().map(|command| command.line()).collect(),
                _ => Vec::new(),
            }
        };
        workspace.update_in(cx, |workspace, window, cx| {
            let mut s1 = session("s1", "claude", 1);
            s1.status = Status::NeedsYou;
            s1.context = Some((50_000, 200_000));
            s1.compact = true;
            workspace.projects = vec![CodeProject {
                id: "p".into(),
                name: "docs".into(),
                branch: None,
                pinned: false,
                remotes: Vec::new(),
                sessions: vec![s1],
                machine: None,
                added_at: 0,
                empty_workspace: false,
            }];
            workspace.view = View::Code(CodeView::new("s1".into(), window, cx));
            assert!(workspace.turn_busy());

            // queued: each waits in order, and nothing runs.
            for text in ["/context", "/compact keep tests", "/clear"] {
                assert!(workspace.slash_submit(text, window, cx));
            }
            assert_eq!(lines(workspace), ["/context", "/compact keep tests", "/clear"]);
            assert_eq!(workspace.composer.state(cx).note, None);
            workspace.run_due_command(window, cx);
            assert_eq!(lines(workspace).len(), 3, "nothing runs while the turn is open");

            // removed: X takes one back, and it never runs.
            let clear = match &workspace.view {
                View::Code(view) => view.dock.commands[2].id,
                _ => unreachable!(),
            };
            workspace.take_back_command(clear, cx);
            assert_eq!(lines(workspace), ["/context", "/compact keep tests"]);

            // /model does not queue: its picker opens during the turn.
            assert!(workspace.slash_submit("/model", window, cx));
            assert!(matches!(&workspace.view, View::Code(view) if view.dock.menu == Some(Menu::Model)));
            assert_eq!(lines(workspace).len(), 2);

            // running -> done: the turn ends, the first runs and leaves the queue; the next waits its own check.
            for project in &mut workspace.projects {
                for session in &mut project.sessions {
                    session.status = Status::Idle;
                }
            }
            assert!(workspace.command_due());
            workspace.run_due_command(window, cx);
            assert_eq!(lines(workspace), ["/compact keep tests"]);
            assert_eq!(
                workspace.composer.state(cx).note.as_deref(),
                Some("Context: 25% used (50K of 200K tokens).")
            );
            workspace.run_due_command(window, cx);
            assert!(lines(workspace).is_empty());
            assert!(!workspace.command_due());

            // /clear when idle: the new session form, on the same project and agent; the old session stays.
            let mut s2 = session("s2", "codex", 2);
            s2.model = Some("gpt-5".into());
            workspace.projects[0].sessions.push(s2);
            workspace.view = View::Code(CodeView::new("s2".into(), window, cx));
            assert!(workspace.slash_submit("/clear", window, cx));
            assert!(matches!(workspace.view, View::NewCode));
            assert_eq!(workspace.code_form.project.as_deref(), Some("p"));
            assert_eq!(workspace.code_form.agent, SessionAgent::Codex);
            assert_eq!(workspace.code_form.model.as_deref(), Some("gpt-5"));
            assert_eq!(workspace.projects[0].sessions.len(), 2);
        });
    }

    #[test]
    fn the_menu_opens_on_a_bare_slash_word() {
        assert_eq!(slash_query("/"), Some(String::new()));
        assert_eq!(slash_query("/Vercel:De"), Some("vercel:de".into()));
        assert_eq!(slash_query("/tdd now"), None);
        assert_eq!(slash_query("hi /tdd"), None);
        assert_eq!(slash_query("/a\nb"), None);
    }

    #[test]
    fn the_menu_opens_on_a_slash_word_anywhere_at_the_caret() {
        let at = |text: &str| slash_at(text, text.len()).map(|slash| (slash.at.query, slash.at.start, slash.inline));
        assert_eq!(at("/tdd"), Some(("tdd".into(), 0, false)));
        assert_eq!(at("run /TD"), Some(("td".into(), 4, true)));
        assert_eq!(at("first line\n/re"), Some(("re".into(), 11, true)));
        assert_eq!(at("open src/main"), None);
        assert_eq!(at("/tdd now"), None);
        assert_eq!(at("a /b/c"), None);
        // The caret must end the word: the menu stays shut while it sits inside one.
        assert_eq!(slash_at("run /tdd now", 7), None);
        let args = slash_at("/tdd now", 4).unwrap();
        assert_eq!((args.at.query.as_str(), args.inline), ("tdd", false));
    }

    #[test]
    fn commands_start_with_nexus_and_rename_clashes() {
        let reported = [
            "tdd".to_string(),
            "model".to_string(),
            "__hidden".to_string(),
            "tdd".to_string(),
        ];
        let names: Vec<_> = slash_commands(SessionAgent::Claude, Some(&reported), false)
            .into_iter()
            .map(|command| command.name)
            .collect();
        assert_eq!(
            names[..16],
            [
                "browser",
                "terminal",
                "status",
                "model",
                "effort",
                "permissions",
                "compact",
                "context",
                "clear",
                "restart",
                "name",
                "rename",
                "mcp",
                "help",
                "btw",
                "side"
            ]
        );
        assert_eq!(names[16..], ["tdd", "agent:model"]);
        assert_eq!(slash_commands(SessionAgent::Codex, Some(&reported), false).len(), 16);
    }

    #[test]
    fn matches_that_start_with_the_query_come_first() {
        let reported = ["review".to_string(), "code-review".to_string()];
        let names: Vec<_> = match_commands(slash_commands(SessionAgent::Claude, Some(&reported), false), "rev")
            .into_iter()
            .map(|command| command.name)
            .collect();
        assert_eq!(names, ["review", "code-review"]);
    }

    #[test]
    fn nexus_commands_open_their_control() {
        let commands = slash_commands(SessionAgent::Claude, Some(&["tdd".to_string()]), true);
        for (command, action) in [
            ("browser", Action::Browser),
            ("terminal", Action::Terminal),
            ("status", Action::Status),
            ("model", Action::Model),
            ("effort", Action::Effort),
            ("permissions", Action::Permissions),
            ("compact", Action::Compact),
            ("context", Action::Context),
            ("clear", Action::Clear),
            ("restart", Action::Restart),
            ("name", Action::Name),
            ("rename", Action::Name),
            ("mcp", Action::Mcp),
            ("help", Action::Help),
            ("btw", Action::SideChat),
            ("side", Action::SideChat),
        ] {
            for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Nexus] {
                assert_eq!(
                    submission(&format!("/{command}"), &slash_commands(agent, None, false)),
                    Submission::Action(action)
                );
            }
        }
        assert_eq!(submission("/compact", &commands), Submission::Action(Action::Compact));
        assert_eq!(
            submission("/compact keep the design", &commands),
            Submission::Compact("keep the design".into())
        );
        assert_eq!(submission("/restart", &commands), Submission::Action(Action::Restart));
        assert!(matches!(submission("/restart now", &commands), Submission::Refused(_)));
        assert_eq!(submission("/model", &commands), Submission::Action(Action::Model));
        assert!(matches!(submission("/model opus", &commands), Submission::Refused(_)));
        assert!(matches!(submission("/tdd go", &commands), Submission::Refused(_)));
        assert_eq!(submission("/unknown", &commands), Submission::Text);
        assert_eq!(submission("hello", &commands), Submission::Text);
        assert_eq!(submission("/status", &commands), Submission::Action(Action::Status));
        // With no session yet, /status says to start one.
        let none = super::no_session(commands);
        assert_eq!(
            submission("/status", &none),
            Submission::Refused("Start a session first.".into())
        );
    }

    #[test]
    fn name_sets_shows_and_clears_and_is_never_a_prompt() {
        let commands = slash_commands(SessionAgent::Claude, Some(&["name".to_string()]), true);
        assert_eq!(
            submission("/name orchestrator", &commands),
            Submission::Name("orchestrator".into())
        );
        assert_eq!(
            submission("/Name  orchestrator ", &commands),
            Submission::Name("orchestrator".into())
        );
        assert_eq!(submission("/name --clear", &commands), Submission::Name(String::new()));
        assert_eq!(submission("/name", &commands), Submission::Action(Action::Name));
        // A name the store will refuse is still never a prompt: the update refuses it with its reason.
        assert_eq!(
            submission("/name two words", &commands),
            Submission::Name("two words".into())
        );
        assert_eq!(name_note(Some("orchestrator")), "This session is named orchestrator.");
        assert_eq!(
            name_note(None),
            "This session has no name. Type /name and a name to give it one."
        );
    }

    #[test]
    fn rename_is_name_and_replaces_the_agents_rename() {
        let reported = ["rename".to_string(), "Rename".to_string(), "tdd".to_string()];
        let commands = slash_commands(SessionAgent::Claude, Some(&reported), false);
        // One /rename, Nexus's: the agent's is not listed, not even as agent:rename.
        let renames: Vec<_> = commands
            .iter()
            .filter(|command| command.name.to_lowercase().contains("rename"))
            .map(|command| (command.name.as_str(), command.action))
            .collect();
        assert_eq!(renames, [("rename", Some(Action::Name))]);
        assert!(commands.iter().any(|command| command.name == "tdd"));
        assert_eq!(
            submission("/rename orchestrator", &commands),
            Submission::Name("orchestrator".into())
        );
        assert_eq!(
            submission("/rename --clear", &commands),
            Submission::Name(String::new())
        );
        assert_eq!(submission("/rename", &commands), Submission::Action(Action::Name));
    }

    /// `/name` in a workspace over a real runner and store: it shows, sets and clears the open session's name, a
    /// taken name comes back as the store's refusal under the composer with the old name kept, and a new session's
    /// composer refuses it.
    #[gpui_kit::test]
    fn name_reaches_the_store_and_a_refusal_keeps_the_old_name(cx: &mut gpui_kit::TestAppContext) {
        use crate::code::{CodeProject, CodeSession};
        use crate::code_run::CodeEvent;
        use crate::workspace::{View, Workspace, code_view::CodeView, machine_source::MachineSource};
        use futures::StreamExt as _;
        use nexus_workbench::store::{Store, ThreadRecord};
        use std::rc::Rc;
        use std::sync::Arc;

        let id = uuid::Uuid::new_v4().simple().to_string();
        let data = std::env::temp_dir().join(format!("ngs-name-{}", &id[..8]));
        std::fs::create_dir_all(&data).expect("a temporary folder");
        let scope = "http://127.0.0.1:9|org-name".to_string();
        let store = Store::open(&data.join("workbench.sqlite3")).expect("the store opens");
        let now = nexus_workbench::now_ms();
        let project = store.add_project(&data, now).expect("a project");
        let summary = |id: &str, title: &str, name: &str| {
            serde_json::from_value::<nexus_workbench::event::ThreadSummary>(serde_json::json!({
                "id": id, "projectId": project.id, "title": title, "agent": "claude", "model": null,
                "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
                "contextTokens": null, "contextWindow": null, "createdAt": now, "updatedAt": now, "archived": false,
                "name": name,
            }))
            .expect("a session")
        };
        for (id, title, name) in [("s1", "Deploy the docs", "alpha"), ("s2", "Review", "taken")] {
            store
                .insert_thread(&ThreadRecord {
                    summary: summary(id, title, name),
                    native_id: format!("native-{id}"),
                    native_started: false,
                    scope: scope.clone(),
                    fork_from: None,
                    seed: None,
                    automatic_title: false,
                    delivered_seq: 0,
                    halt: None,
                })
                .expect("saved");
        }
        let name_of = |store: &Store| store.thread("s1").expect("read").expect("s1").summary.name;
        let (runner, mut events) = crate::code_run::test_runner(data.clone(), &scope);
        // The runner lives in this test's window: a running pull request watch would reach every later window test
        // from the `nexus-code` thread, and GPUI's test scheduler aborts the binary on that.
        assert!(
            !crate::pr_watch::GpuiShell::running(),
            "a test runner leaves the app's pull request watch off"
        );
        // The next runner event, or a failure after 20 seconds.
        let mut next = move || {
            crate::code_run::runtime()
                .block_on(async { tokio::time::timeout(std::time::Duration::from_secs(20), events.next()).await })
                .expect("the runner answers")
                .expect("the runner runs")
        };

        // The runner answers from its own threads, as in the app.
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (gateway, _gateway_events) = crate::gateway::Gateway::start();
        let (_send, code_events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let session = CodeSession::of(summary("s1", "Deploy the docs", "alpha"));
        let project_id = session.project_id.clone();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                Arc::new(gateway),
                code_events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = gpui_kit::Task::ready(());
            workspace.code = None;
            workspace.runner = Some(Rc::new(runner));
            workspace.auth = crate::workspace::Auth::SignedIn;
            workspace.projects = vec![CodeProject {
                id: session.project_id.clone(),
                name: "docs".into(),
                branch: None,
                pinned: false,
                remotes: Vec::new(),
                sessions: vec![session],
                machine: None,
                added_at: 0,
                empty_workspace: false,
            }];
            workspace.view = View::Code(CodeView::new("s1".into(), window, cx));
            // Drawing the open session reads no store in the data folder: no agents read, no project commands read.
            workspace.side.fixture_session("s1");
            workspace.side.agents = Some(crate::workspace::agents_tool::AgentsTool::resting("s1".into(), cx));
            crate::project_commands::saved(&project_id, Vec::new(), cx);
            workspace
        });

        workspace.update_in(cx, |workspace, window, cx| {
            // Shown alone: the name the session has.
            assert!(workspace.slash_submit("/name", window, cx));
            assert_eq!(
                workspace.composer.state(cx).note.as_deref(),
                Some("This session is named alpha.")
            );
            workspace.composer.edit(cx, |composer, _| composer.note = None);
            assert!(workspace.slash_submit("/rename", window, cx));
            assert_eq!(
                workspace.composer.state(cx).note.as_deref(),
                Some("This session is named alpha.")
            );
            // Taken: never a prompt, and the update goes to the store.
            workspace
                .composer
                .text
                .update(cx, |input, cx| input.set_value("/name taken", window, cx));
            assert!(workspace.slash_submit("/name taken", window, cx));
            assert!(workspace.composer.text.read(cx).value().is_empty());
        });
        let refusal = loop {
            if let CodeEvent::Failed(error) = next() {
                break error;
            }
        };
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.on_code_events(vec![CodeEvent::Failed(refusal)], window, cx);
            let note = workspace
                .composer
                .state(cx)
                .note
                .as_deref()
                .unwrap_or_default()
                .to_string();
            assert!(note.contains("taken by"), "the store's refusal shows: {note}");
        });
        assert_eq!(
            name_of(&store).as_deref(),
            Some("alpha"),
            "a refused name keeps the old one"
        );

        for (prompt, want) in [
            ("/name beta", Some("beta")),
            ("/rename gamma", Some("gamma")),
            ("/name --clear", None),
        ] {
            workspace.update_in(cx, |workspace, window, cx| {
                assert!(workspace.slash_submit(prompt, window, cx));
            });
            while name_of(&store).as_deref() != want {
                if let CodeEvent::Failed(error) = next() {
                    panic!("{prompt} was refused: {error}");
                }
            }
        }

        // A new session has nothing to name yet.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.view = View::NewCode;
            for prompt in ["/name", "/name beta"] {
                workspace.composer.edit(cx, |composer, _| composer.note = None);
                assert!(workspace.slash_submit(prompt, window, cx));
                assert_eq!(
                    workspace.composer.state(cx).note.as_deref(),
                    Some("Start a session first.")
                );
            }
        });
        assert_eq!(name_of(&store), None);
        drop(store);
        let _ = std::fs::remove_dir_all(data);
    }

    #[gpui_kit::test]
    fn slash_pickers_keep_their_destination_and_attachments_despite_stale_model_popups(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::workspace::{
            View, Workspace, code_dock::Menu, code_view::CodeView, machine_source::MachineSource, new_code::LaunchMenu,
        };
        use gpui_kit::Keystroke;
        use std::sync::Arc;

        let _agents = crate::code_run::fixture_agents(Vec::new());
        cx.update(gpui_kit::init);
        let (gateway, _events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            )
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.draft.files.push(crate::attachments::Attachment {
                artifact: None,
                id: 1,
                name: "draft.txt".into(),
                bytes: Arc::new(b"keep this attachment".to_vec()),
                media_type: None,
                thumbnail: None,
            });
            for session in [false, true] {
                workspace.view = if session {
                    View::Code(CodeView::new("fixture-session".into(), window, cx))
                } else {
                    View::NewCode
                };
                for (command, menu) in [
                    ("model", Menu::Model),
                    ("effort", Menu::Effort),
                    ("permissions", Menu::Mode),
                ] {
                    workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Model));
                    if let View::Code(view) = &mut workspace.view {
                        view.dock.menu = Some(Menu::Model);
                    }
                    let prompt = format!("/{command}");
                    workspace.composer.text.update(cx, |input, cx| {
                        input.set_value(prompt.clone(), window, cx);
                        input.focus(window, cx);
                    });
                    // The global key interceptor runs before the text area's Enter action.
                    workspace.on_keystroke(&Keystroke::parse("enter").unwrap(), window, cx);
                    assert_eq!(workspace.composer.text.read(cx).value().as_ref(), prompt);
                    assert!(workspace.slash_submit(&prompt, window, cx));
                    if let View::Code(view) = &workspace.view {
                        assert_eq!(view.dock.menu, Some(menu));
                        assert_eq!(workspace.overlay.launch_menu(), None);
                    } else {
                        // The model panel holds the effort and the permissions too.
                        assert_eq!(workspace.overlay.launch_menu(), Some(LaunchMenu::Model));
                    }
                    assert!(workspace.composer.text.read(cx).value().is_empty());
                    assert_eq!(workspace.draft.files[0].bytes.as_slice(), b"keep this attachment");
                }
            }
        });
    }
}
