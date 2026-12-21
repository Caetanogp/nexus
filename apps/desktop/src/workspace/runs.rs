//! Where a Code session's commands go: this computer's runner (`code_run.rs`), or the server the session or project is
//! on (`machines.rs`). A server takes the same `wb_*` calls, with the same arguments,
//! relayed through `machine_call`. What a server's command reports comes back to the window as the runner's events do, so a new
//! session opens and a failure shows the same way.
//!
//! The commands themselves (`Runs`, `Relay`) are `nexus_desktop_sessions::runs`; this file picks them for a session
//! and opens the Code store.

use crate::workspace::gateway_access::AccountApp;
use nexus_desktop_services::org_rename;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Window};
use nexus_workbench::event::Decision;

use super::{Auth, View, Workspace, inbox_marks, read_only};
use crate::code::CodeStore;
use crate::code_run::{CodeEvent, CodeRunner};
pub(crate) use nexus_desktop_sessions::runs::{Relay, Runs, Source};

impl Workspace {
    /// A command answered: the queued rows take presses again. While a Send now or take back is out, the row dims and
    /// a second press does nothing (`Dock::acting`); a failure note passes over the composer (`ComposerFrame::pass_note`).
    pub(super) fn queue_actions_answered(&mut self) {
        if let View::Code(view) = &mut self.view {
            view.dock.acting.clear();
        }
    }

    /// The commands for session or project `id`: its server's, else this computer's runner (None while the Nexus app
    /// holds this computer's sessions).
    pub(super) fn runs(&self, id: &str) -> Option<Runs> {
        #[cfg(test)]
        if let Some(runs) = self.code_state.run_fixtures.get(id) {
            return Some(runs.clone());
        }
        if self.is_local() {
            return self.runner.clone().map(Runs::Here);
        }
        let machines = crate::machines::get();
        match machines.machine_of(id) {
            Some(machine) => Some(Runs::There(Relay::new(machine, machines, self.relay.clone()))),
            None => self.runner.clone().map(Runs::Here),
        }
    }

    /// A notification's "Allow once" (`notify::ALLOW`): allows `request_id` of `thread_id` once, as its card's Allow
    /// does. False when this window has no commands for it (the Nexus app holds this computer's sessions).
    pub fn allow_notified(&self, thread_id: &str, request_id: &str) -> bool {
        let Some(runs) = self.runs(thread_id) else {
            return false;
        };
        runs.approve(
            thread_id.to_string(),
            request_id.to_string(),
            Decision::Allow,
            None,
            None,
            None,
        );
        true
    }
}

/// Opening the Code store, and running its sessions in this window when the Nexus app does not.
impl Workspace {
    /// Open the Code sessions store for this Gateway and `org`, as the Nexus app scopes them (`<gateway>|<org>`).
    /// This build runs the sessions when the Nexus app does not (`code_run.rs`); else it only reads them.
    pub(super) fn open_code_store(&mut self, org: &str, window: &mut Window, cx: &mut Context<Self>) {
        let scope = format!("{}|{}", self.gateway.url(), org);
        self.open_code_scope(scope.into(), window, cx);
    }

    pub(super) fn open_code_scope(
        &mut self,
        scope: nexus_workbench::session_scope::SessionScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.code_scope.as_deref() != Some(scope.as_str()) {
            self.side.clear_side_chats(cx);
            // Another scope's lists wait for their first read (`sidebar_loading`); the same scope opened again keeps
            // its rows on screen while they are read again.
            self.code_list.loaded = false;
        }
        if let View::Code(view) = &mut self.view {
            view.reading = None;
            view.read_again = false;
        }
        self.code_list.cancel();
        self.code_scope = Some(scope.as_str().to_owned());
        self.code_state.gateway_tree.for_scope(scope.as_str());
        inbox_marks::ensure(self.session_notice_scope(cx).as_deref(), cx);
        self.load_diff_comments(cx);
        match &self.runner {
            Some(runner) => {
                crate::windows::acp_review::set_runner_scope(runner, scope.as_str(), cx);
                self.set_session_setup_target(runner, scope.as_str(), cx);
            }

            None => self.try_run_code(window, cx),
        }
        // While the runner's start opens the store, the start brings the schema up to date. A second writer here
        // would only wait for its lock. A refused start does the migration then (`windows/runner_start.rs`).
        if self.runner.is_none()
            && !crate::windows::runner_starting(cx)
            && let Some(data) = crate::paths::data_dir()
        {
            cx.background_spawn(async move { crate::local_store::migrate(&data) })
                .detach();
        }
        match CodeStore::open(scope) {
            Ok(mut store) => {
                if self.byo_entry()
                    && matches!(self.auth, Auth::SignedIn)
                    && let Some(store) = &mut store
                {
                    store.include_local();
                }
                self.code = store;
                self.code_list.error = None;
            }
            Err(error) => {
                self.code = None;
                self.code_list.error = Some(format!("Could not read Code sessions: {error}").into());
            }
        }
        self.refresh_code(cx);
        // Agents an update stopped with the person's confirmation go on now that this scope's runner is here.
        self.continue_confirmed_update_agents(cx);
    }

    /// Try the store's lock once, and run the Code sessions here when it is taken. With the app shell, the store opens
    /// on the background executor: this window is read-only (`Owner::Opening`) until it adopts the runner.
    pub(super) fn try_run_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.code_scope.clone() else {
            return;
        };
        // Isolated view tests supply their snapshots; never run a native file watcher on their scheduler.
        #[cfg(test)]
        if self.byo_entry() && self.local_mode.isolated {
            return;
        }
        // The runner another window, or a closed one, holds (`windows.rs`), else a start on the background executor.
        let started = match crate::windows::runner(cx, self.gateway.url(), &scope, self.gateway.runner_sign_in()) {
            Ok(crate::windows::Runner::Ready(runner)) => Ok(runner),
            Ok(crate::windows::Runner::Opening) => {
                // Read-only until the store opens: the window adopts the runner then (`adopt_runner`).
                self.owner = self.owner.opening();
                return;
            }
            Err(refused) => Err(refused),
        };
        self.owner = self.owner.tried(
            started.as_ref().map(|_| ()).map_err(Clone::clone),
            std::time::Instant::now(),
        );
        let Ok(runner) = started else {
            self.read_agents_here(cx);
            return;
        };
        self.set_session_setup_target(&runner, &scope, cx);
        self.runner = Some(runner);
        self._take_over = None;
        // This computer's sessions can be asked who controlled them now (`controlled_from.rs`), and a tool request
        // waiting on the card takes the keys (`approval_keys.rs`).
        self.probe_controlled_from(cx);
        self.dock_request_changed(cx);
        // Cloud machines and organization notifications only run for an account.
        if let Some(account) = self.account_gateway() {
            account.update_workspace_services(true);
        }
        read_only::took_over(window, cx);
    }

    pub(super) fn set_session_setup_target(&self, runner: &Rc<CodeRunner>, scope: &str, cx: &mut App) {
        let target = self
            .account_gateway()
            .zip(self.org_scope.account(cx))
            .filter(|(gateway, account)| scope == format!("{}|{}", gateway.url(), account.org));
        let Some((gateway, account)) = target else {
            runner.set_mcp_setup_target(scope, None);
            return;
        };
        let accepted = self.gateway_account_authority.as_ref().and_then(|execution| {
            crate::windows::acp_review::canonical_account(gateway.url(), execution, cx)
                .map(|canonical| (execution, canonical))
        });
        // The composer and ACP review share the same app backend.
        let mcp_account = accepted.as_ref().map_or(&gateway, |(_, canonical)| canonical);
        let mcp_target = (!account.org_name.is_empty()).then(|| (mcp_account.clone(), account.org_name.clone()));
        runner.set_mcp_setup_target(scope, mcp_target);
        if !self.panel
            && let Some((execution, canonical)) = accepted
        {
            let account = account.clone();
            crate::windows::acp_review::account_read(runner, scope, &account, execution, canonical, cx);
        }
    }

    /// Another window started the runner (`windows.rs`): this one runs the sessions too, no longer read-only.
    pub(crate) fn adopt_runner(&mut self, runner: Rc<CodeRunner>, window: &mut Window, cx: &mut Context<Self>) {
        if self.runner.is_some() {
            return;
        }
        if let Some(scope) = &self.code_scope {
            crate::windows::acp_review::set_runner_scope(&runner, scope, cx);
        }
        self.owner = self.owner.tried(Ok(()), std::time::Instant::now());
        self.runner = Some(runner);
        self._take_over = None;
        // This computer's sessions can be asked who controlled them now (`controlled_from.rs`), and a tool request
        // waiting on the card takes the keys (`approval_keys.rs`).
        self.probe_controlled_from(cx);
        self.dock_request_changed(cx);
        if let Some(account) = self.account_gateway() {
            account.update_workspace_services(true);
        }
        read_only::took_over(window, cx);
        if let Some(scope) = self.code_scope.clone() {
            self.open_code_scope(scope.into(), window, cx);
        }
        // The new session form asked for this before the runner was here (`open_new_code_form`).
        self.refresh_auto_route(cx);
        self.update_code_blocker();
        // Links found while read-only, such as Import's, reach the store now.
        self.link_project_folders(cx);
        cx.notify();
    }

    /// The runner's start on the background executor was refused (`windows/runner_start.rs`): read-only here.
    pub(crate) fn runner_refused(&mut self, refused: crate::owner::Refused, cx: &mut Context<Self>) {
        // A window with no Code scope did not ask for the runner. A window opened during the start did, by its scope.
        if self.runner.is_some() || self.code_scope.is_none() {
            return;
        }
        // A take-over keeps its wait: its next poll tries the lock again (`take_over`).
        self.owner = self.owner.tried(Err(refused), std::time::Instant::now());
        self.read_agents_here(cx);
        self.update_code_blocker();
        cx.notify();
    }

    /// Read only: the agents' models still come from this computer, so the chips name them.
    fn read_agents_here(&mut self, cx: &mut Context<Self>) {
        if !self.code_agents.is_empty() {
            return;
        }
        let agents = crate::code_run::read_agents();
        cx.spawn(async move |this, cx| {
            if let Ok(agents) = agents.await {
                let _ = this.update(cx, |this, cx| {
                    if this.code_agents.is_empty() {
                        this.code_agents = agents;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Whether this window waits for `event`, a reply to what it asked (`windows::Reach::Waiting`): a session it is
    /// starting, or a clone it runs.
    pub(crate) fn waits_for(&self, event: &CodeEvent, cx: &App) -> bool {
        match event {
            // The window that started it, by its draft view: not every window that waits on a start.
            CodeEvent::Created { draft, .. } | CodeEvent::StartFailed { draft, .. } => {
                self.code_form.starting.as_ref() == Some(draft)
                    || self.cloud_ui.starts.going(draft)
                    || self.local_mode.starts.contains_key(draft)
                    || matches!(&self.view, View::Code(view) if view.is_draft() && view.id == *draft)
            }
            CodeEvent::Cloned(_) => self.cloning(cx),
            CodeEvent::AppAction(notice) => matches!(&self.view, View::Code(view) if view.id == notice.thread_id),
            _ => false,
        }
    }

    /// "Take over": the person quits the Nexus app, and this build tries the lock until it is free or the wait ends.
    /// The Nexus app is never stopped from here (`owner.rs`).
    pub(super) fn take_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.owner = self.owner.take_over(std::time::Instant::now());
        if !self.owner.polling() {
            return;
        }
        self._take_over = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(crate::owner::POLL).await;
                let polling = this.update_in(cx, |this, window, cx| {
                    this.try_run_code(window, cx);
                    if this.runner.is_some()
                        && let Some(scope) = this.code_scope.clone()
                    {
                        // The store may not have existed while the Nexus app never wrote it: open it now.
                        this.open_code_scope(scope.into(), window, cx);
                        if let Some(runner) = &this.runner {
                            runner.load_access();
                        }
                    }
                    cx.notify();
                    this.owner.polling()
                });
                if !matches!(polling, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }
}

/// What this window's Code sessions report: streamed text, the store read again, a new session or a problem.
impl Workspace {
    /// The open session's answer streamed further (`stream.rs`): draw it, keeping the end in view when it was.
    pub(super) fn sync_stream(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.open_side_chat() {
            chat.update(cx, |chat, cx| chat.sync_stream(cx));
        }
        if self.stream_changed(cx) {
            self.notify_code_view(cx);
        }
    }

    pub(super) fn stream_changed(&mut self, cx: &mut Context<Self>) -> bool {
        let View::Code(view) = &mut self.view else {
            return false;
        };
        // The transcript's list follows its own end (`FollowMode::Tail`) when the tail item is measured again.
        let store = crate::stream::DraftStore::from_machine(self.machine_source.machine_of(&view.id));
        let text = crate::stream::text(&store, &view.id);
        // What the running sub-agents are still writing, drawn at the end of their open rows.
        let running: Vec<String> = view
            .agents
            .iter()
            .filter(|(_, at)| at.running)
            .map(|(call, _)| call.clone())
            .collect();
        let drafts = crate::stream::agent_texts(&store, &view.id, running.iter().map(String::as_str));
        let agents = view.stream_agents(drafts);
        // A spoken turn hears the answer as the agent writes it (`session_voice.rs`).
        self.code_state
            .voice
            .follow(&view.id, &view.blocks, text.as_deref(), cx);
        view.stream(text, cx) | agents
    }

    /// Read the projects again, this computer's then each server's, and the open Code session when it moved.
    pub(super) fn refresh_code(&mut self, cx: &mut Context<Self>) {
        let _span = crate::watchdog::span("Workspace::refresh_code");
        self.update_code_blocker();
        // The service connected, the files went or the session opened: a held send goes (`held_send.rs`).
        self.held_send_check(cx);
        self.refresh_code_overview(cx);
        self.read_code_transcript(cx);
        // The open side chat reads its own store too, rather than waiting for its two-second read.
        if let Some(chat) = self.open_side_chat() {
            chat.read(cx).store_changed();
        }
        super::session_result_body::discard_revoked(self, cx);
        if self.stream_changed(cx) {
            cx.notify();
        }
        self.sync_working();
    }

    /// A message to `session` on a server or cloud machine: on a cloud machine, behind a message on its way, it stays
    /// here, where it can still be rewritten, and goes once nothing is ahead of it (`outgoing.rs`). Files in pieces go
    /// at once, as does any message to a server, which answers at once. Returns the message when it goes now.
    pub(super) fn hold_behind(
        &mut self,
        session: &str,
        text: String,
        attachments: crate::attachments::Draft,
        queued: bool,
    ) -> Option<(String, crate::attachments::Draft)> {
        if !self.cloud_delivering(session)
            || attachments.sends_in_pieces()
            || !self.cloud_ui.outgoing.holds_back(session)
        {
            return Some((text, attachments));
        }
        let message = crate::cloud::waiting::Message {
            id: 0,
            text,
            attachments,
            queued,
            ..Default::default()
        };
        match self.cloud_ui.outgoing.hold_back(session, message) {
            crate::cloud::waiting::Push::Queued => None,
            // A full queue: this one goes now, behind the others on their way.
            crate::cloud::waiting::Push::Full(message) | crate::cloud::waiting::Push::Late(message) => {
                Some((message.text, message.attachments))
            }
        }
    }

    /// Once nothing is on its way to `session`'s machine, the next message held here behind it goes, on the queue as it
    /// showed (`outgoing.rs`).
    pub(super) fn flush_held_outgoing(&mut self, session: &str, cx: &mut Context<Self>) {
        let Some((runs, route)) = self.routed(session) else {
            return;
        };
        let Some(message) = self.cloud_ui.outgoing.next_held(session) else {
            return;
        };
        let after = match &self.view {
            View::Code(view) if view.id == session => crate::outgoing::last_logged(view.loaded, &view.blocks),
            _ => None,
        };
        self.sending_to_cloud(session, cx);
        // It keeps the id it was given while it waited here, so the answer that names it ends it (`outgoing.rs`).
        let message_id = match message.send_id.as_str() {
            "" => nexus_desktop_sessions::send_once::new_id(),
            id => id.to_string(),
        };
        let place = super::cloud_outgoing::Place::Queue;
        let outgoing = &mut self.cloud_ui.outgoing;
        outgoing.sent(session, message_id.clone(), message.text.clone(), after, place);
        runs.send(&route, message_id, message.text, message.attachments, message.queued);
        cx.notify();
    }

    /// What this build's Code sessions report: read the store again, open a new session, or show a problem.
    pub(crate) fn on_code_events(&mut self, events: Vec<CodeEvent>, window: &mut Window, cx: &mut Context<Self>) {
        let _span = crate::watchdog::span("Workspace::on_code_events");
        // Streamed text alone: the open view draws it, and nothing is read again (`stream.rs`).
        if events.iter().all(|event| matches!(event, CodeEvent::Streamed)) {
            self.sync_stream(cx);
            return;
        }
        if events.iter().all(|event| {
            matches!(
                event,
                CodeEvent::LocalAcpAdmissionChanged | CodeEvent::LocalAcpHistoryChanged
            )
        }) {
            self.poll_custom_sidebar(
                events
                    .iter()
                    .any(|event| matches!(event, CodeEvent::LocalAcpHistoryChanged)),
                cx,
            );
            return;
        }
        for event in events {
            match event {
                // A command answered: a queued row's Send now or take back is over (`queue_actions_answered`).
                CodeEvent::Changed => self.queue_actions_answered(),
                CodeEvent::Streamed | CodeEvent::LocalAcpAdmissionChanged | CodeEvent::LocalAcpHistoryChanged => {}
                // The machine took a message: the session's own state follows, and its queue row goes
                // (`outgoing.rs`). The next message held here behind it goes.
                CodeEvent::Sent { thread_id, message_id } => {
                    self.cloud_ui.outgoing.answered(&thread_id, &message_id);
                    self.cloud_event(crate::session_model::Event::Taken(thread_id.clone()), cx);
                    self.flush_held_outgoing(&thread_id, cx);
                }
                // The now line names what the message waits on (`pending_sends.rs`).
                CodeEvent::SendStep(step) => {
                    self.cloud_ui.outgoing.step(&step.thread_id, step.step);
                    cx.notify();
                }
                CodeEvent::TurnEnded(id) => self.update_followed_share(&id, cx),
                CodeEvent::AppAction(notice) => self.show_app_action(notice, cx),
                // The draft view takes the session's id in place; with it closed, the session only joins the list.
                CodeEvent::Created { draft, id } => {
                    if self.local_mode.starts.remove(&draft).is_some() {
                        self.record_first_local_turn();
                    }
                    self.release_pending_first_provider(&draft, cx);
                    if self.code_form.fast_start.as_ref() == Some(&draft) {
                        self.code_form.fast_start = None;
                        self.start_fast(&id);
                    }
                    if self.code_form.starting.as_ref() == Some(&draft) {
                        self.code_form.starting = None;
                        self.clear_first_provider(cx);
                        // Started from a sidebar project with no repository: the session is filed there.
                        self.file_new_chat(&id);
                    }
                    if let Some(started) = self.cloud_ui.starts.take(&draft) {
                        self.place_project_start(&started.start);
                        self.started_in_cloud(&id, cx);
                        if let Some(home) = started.home.clone() {
                            self.groups.groups.file(&id, Some(home));
                            self.save_groups();
                        }
                        self.cloud_ui.starts.made(&id, started);
                    }
                    // Started from a section's "+": it goes in that section, even with New session opened again since.
                    self.file_section_start(&draft, &id);
                    if self.pending_created(&draft, &id, cx) {
                        self.rename_draft(&draft, &id, cx);
                        self.code_state.held_send.renamed(&draft, &id);
                    }
                    self.refresh_code(cx);
                }
                // A project added from the sidebar or the project menu opens a new session in it.
                CodeEvent::ProjectAdded {
                    id, scope, generation, ..
                } => {
                    if self.project_scope_ready(cx)
                        && self.code_scope.as_deref() == Some(scope.as_str())
                        && self
                            .runner
                            .as_ref()
                            .is_some_and(|runner| runner.owns_project_result(&scope, generation))
                    {
                        // A folder a Gateway project's set-up dialog made is that project's copy.
                        // Minimized, it takes nothing: its chip says Ready instead.
                        let opens = super::project_clone_here::CloneHere::link(self, &id, cx);
                        // Its head joins the list wherever its order puts it: the list scrolls to it.
                        self.sidebar.edit(cx, |sidebar, cx| sidebar.reveal(&id, cx));
                        if opens {
                            self.open_new_code_in(id, window, cx);
                        }
                    } else {
                        self.project_add_refused("The project was added, but the active workspace changed.", cx);
                    }
                }
                CodeEvent::ProjectAddFailed { error, .. } => {
                    self.groups.link_next_added = None;
                    self.show_project_add_failure(&error, cx)
                }
                CodeEvent::Cloned(cloned) => self.cloned(cloned, window, cx),
                CodeEvent::Agents(agents) => {
                    self.code_agents = agents;
                    self.default_to_installed_agent();
                    self.refresh_auto_route(cx);
                }
                // Read with the sign-in it names: another organization's answer, landing after a switch, is dropped.
                CodeEvent::Access { credential, access } => {
                    if credential.is_some() && credential == self.gateway.marker() {
                        self.code_form.access = Some(access);
                        self.refresh_auto_route(cx);
                        self.plans_access_read(window, cx);
                        // A key that landed sends the message held for it.
                        self.key_check(window, cx);
                    }
                }
                CodeEvent::Unsent {
                    thread_id,
                    message_id,
                    text,
                    attachments,
                    error,
                } => {
                    // A refusal of a message in the outbox stays in the transcript (`cloud_outgoing.rs`).
                    let outbox = message_id
                        .as_deref()
                        .is_some_and(|id| self.cloud_ui.outgoing.on_its_way(&thread_id, id));
                    if let Some(message_id) = &message_id {
                        self.cloud_ui.outgoing.answered(&thread_id, message_id);
                    }
                    self.code_state.voice.unsent(&thread_id, cx);
                    self.cloud_event(crate::session_model::Event::Refused(thread_id.clone()), cx);
                    if outbox {
                        self.cloud_unsent(&thread_id, text, attachments, error, window, cx);
                    } else {
                        self.unsent(&thread_id, text, attachments, error, window, cx);
                    }
                    // Those held behind it go on, as they would have had they gone with it.
                    self.flush_held_outgoing(&thread_id, cx);
                }
                CodeEvent::StartFailed { draft, error } => {
                    // A spoken first prompt hears that its session did not start (`session_voice.rs`).
                    self.code_state.voice.unsent(&draft, cx);
                    // Another window's start, or one already answered, is not this one's.
                    let ours = self.code_form.starting.as_ref() == Some(&draft);
                    if ours {
                        self.code_form.starting = None;
                    }
                    let cloud = self.cloud_ui.starts.take(&draft);
                    if cloud.is_some() || self.start_upload_unsettled(&draft) {
                        self.fail_start_upload(&draft, window, cx);
                    }
                    let provider_start = self.local_mode.starts.remove(&draft).flatten();
                    self.release_pending_first_provider(&draft, cx);
                    if ours
                        && self.is_local()
                        && matches!(&self.view, View::Code(view) if view.id == draft
                            && view.pending.as_ref().is_some_and(|pending| pending.new.provider.is_some()))
                    {
                        self.edit_pending(window, cx);
                        self.code_form.require_provider_reselection(error);
                        self.load_local_provider_choices(cx);
                        continue;
                    }
                    if let Some(start) = provider_start {
                        self.sync_draft(window, cx);
                        self.restore_submitted_draft(start.submission, None, window, cx);
                        self.local_mode.failed_provider_drafts.insert(start.project, error);
                        continue;
                    }
                    // Gateway refused the start: back to this computer, message kept (`cloud_default.rs`).
                    let refused = cloud.as_ref().and_then(|cloud| cloud.start.run.take_refused());
                    if let Some(line) = refused {
                        let start = cloud.map(|cloud| cloud.start);
                        self.project_start_refused(&draft, start, line, window, cx);
                        continue;
                    }
                    if let Some(cloud) = cloud {
                        let error = crate::cloud::words::start_failure(&cloud.start, &error);
                        // With another session open, its row and a notice say so, and its messages wait in it.
                        if !self.pending_failed(&draft, &error) {
                            let title = crate::cloud::words::session_title(&cloud.start.new.text);
                            self.show_notice(
                                super::cloud_starts::failed_text(&title, &error),
                                None,
                                nexus_desktop_core::notice::NOTICE,
                                cx,
                            );
                        }
                        self.cloud_ui.starts.add(super::cloud_starts::Starting {
                            failed: Some(error.into()),
                            ..cloud
                        });
                    } else if self.pending_failed(&draft, &error) {
                        self.start_waits_for_sign_in(&draft, &error, cx);
                    } else {
                        self.composer.set_note(Some(error.into()), cx);
                    }
                }
                // Another command's failure (approve, stop, rename, the agents' list): a note. A start goes on.
                // Its note passes: it answers one action, not what the person writes. A queued row's Send now or
                // take back that failed can be pressed again (`queue_actions_answered`).
                CodeEvent::Failed(error) => {
                    self.queue_actions_answered();
                    self.composer.pass_note(error, cx);
                }
            }
        }
        super::cloud_saved::SavedStarts::sync(self);
        self.refresh_code(cx);
        // A request for a secret opened or closed (`secret_card.rs`); a consent prompt shows at the next draw.
        self.follow_secret_request(window, cx);
        self.dock_request_changed(cx);
        cx.notify();
    }
}

/// Stop on a session that runs on a server or a cloud machine: "Stopping…" until its turn ends (`code_stop.rs`).
impl Workspace {
    /// Stop the open Code session's turn. On a server or a cloud machine, the composer says "Stopping…" until the
    /// session's list says the turn ended, or until `STOP_CONFIRM` passes.
    pub(super) fn stop_code_turn(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(runs) = self.runs(&id) else {
            return;
        };
        // This computer's runner stops the turn at once.
        if !matches!(runs, Runs::There(_)) {
            runs.interrupt(id);
            return;
        }
        let pressed = std::time::Instant::now();
        // A stop of this session already on its way: nothing is sent twice.
        if !self.code_state.stops.press(&id, pressed) {
            return;
        }
        let Some(answer) = runs.interrupt_answered(id.clone()) else {
            return;
        };
        let answered = id.clone();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = answer
                    && this.code_state.stops.mark(&answered).is_some()
                {
                    this.code_state.stops.failed(&answered);
                    if matches!(&this.view, View::Code(view) if view.id == answered) {
                        this.composer.pass_note(error, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        let deadline = cx
            .background_executor()
            .timer(nexus_desktop_core::agent_children::STOP_CONFIRM);
        cx.spawn(async move |this, cx| {
            deadline.await;
            let _ = this.update(cx, |this, cx| {
                this.code_state.stops.expired(&id, pressed);
                this.show_code_stop(cx);
                cx.notify();
            });
        })
        .detach();
        self.show_code_stop(cx);
        cx.notify();
    }

    /// The session list landed: a stopped session's mark goes, and the composer shows the open session's stop.
    pub(super) fn settle_code_stops(&mut self, cx: &mut Context<Self>) {
        let running: std::collections::HashSet<&str> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.status == crate::code::Status::Running)
            .map(|session| session.id.as_str())
            .collect();
        self.code_state
            .stops
            .read_with(std::time::Instant::now(), |id| running.contains(id));
        self.show_code_stop(cx);
    }

    /// The composer's note for the open session's stop (`code_stop::stop_note`).
    fn show_code_stop(&mut self, cx: &mut Context<Self>) {
        let mark = match &self.view {
            View::Code(view) => self.code_state.stops.mark(&view.id),
            _ => None,
        };
        let current = self.composer.state(cx).note.as_deref();
        if let Some(note) = super::code_stop::stop_note(mark, current) {
            self.composer.set_note(note, cx);
        }
    }
}

/// An organization renamed its handle: bring its local sessions and sidebar back under the new one. The rules and the
/// moves live in `nexus_desktop_services::org_rename`; this runs them after an account read, off the UI thread.
impl Workspace {
    /// After an account read: find the organization's old handles, move their data to the current one, and record
    /// its id with the handle. Gateway is asked about other handles only at the first sign-in with this build.
    pub(super) fn follow_org_rename(
        &mut self,
        account: &crate::gateway::Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(org_id), Some(dirs)) = (account.org_id.clone(), org_rename::Dirs::app()) else {
            return;
        };
        #[cfg(test)]
        if self.account_view_fixture {
            return;
        }
        let gateway = self.gateway.url().to_string();
        let to = account.org.clone();
        let person = account.person_id.clone();
        let marker = self.gateway.marker();
        let lookup = self.account_gateway();
        let task = cx.spawn_in(window, async move |this, cx| {
            let known = cx
                .background_spawn({
                    let (dirs, gateway, org_id, to) = (dirs.clone(), gateway.clone(), org_id.clone(), to.clone());
                    async move { org_rename::previous(&dirs, &gateway, &org_id, &to) }
                })
                .await;
            let mut from: Vec<String> = known.recorded.into_iter().collect();
            // Every old handle got a definite answer. Only then is the new handle recorded: an unanswered lookup is
            // asked again at the next sign-in.
            let mut settled = true;
            if known.first && !known.others.is_empty() {
                match lookup {
                    Some(lookup) => {
                        for handle in known.others {
                            let path = nexus_client::account::handle_redirect(&handle);
                            match lookup.request_detailed(crate::gateway::Verb::Get, path, None).await {
                                Ok(answer) => {
                                    if answer.get("handle").and_then(|now| now.as_str()) == Some(to.as_str()) {
                                        from.push(handle);
                                    }
                                }
                                Err(error) if definite(&error) => {}
                                Err(error) => {
                                    log::warn!("org rename: Gateway did not say where {handle} went: {error}");
                                    settled = false;
                                }
                            }
                        }
                    }
                    None => settled = false,
                }
            }
            let moved = cx
                .background_spawn({
                    let to = to.clone();
                    async move {
                        let mut moved = false;
                        for from in from {
                            let rename = org_rename::Rename {
                                gateway: gateway.clone(),
                                from,
                                to: to.clone(),
                                person: person.clone(),
                                marker: marker.clone(),
                            };
                            let carried = org_rename::carry(&dirs, &rename);
                            org_rename::carry_settings(&rename);
                            moved |= carried.shown;
                            settled &= carried.complete;
                        }
                        // A failed part keeps the old record (or none), so the next sign-in moves what is left.
                        if settled && let Err(error) = org_rename::remember(&dirs, &gateway, &org_id, &to) {
                            log::warn!("org rename: the handle was not recorded: {error}");
                        }
                        moved
                    }
                })
                .await;
            if moved {
                this.update_in(cx, |this, window, cx| this.org_data_moved(&to, window, cx))
                    .ok();
            }
        });
        task.detach();
    }

    /// Data moved under `org`: read its sessions and its sidebar again, while the window still shows it.
    fn org_data_moved(&mut self, org: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.org_scope.account(cx).is_none_or(|account| account.org != org) {
            return;
        }
        self.reload_groups(org);
        self.open_code_store(org, window, cx);
        cx.notify();
    }
}

/// Gateway answered the old-handle lookup with a refusal that will not change on a retry: 404 (no redirect, or the
/// route is off) and other 4xx but 429. A transport failure, 429 or 5xx is asked again at the next sign-in.
fn definite(error: &nexus_client::error::Error) -> bool {
    matches!(error, nexus_client::error::Error::Core(core) if (400..500).contains(&core.status) && core.status != 429)
}
