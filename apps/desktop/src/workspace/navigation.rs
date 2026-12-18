//! The primary window's journal and plain Settings presentation; fresh views perform every read.
use super::runs::Source;
use super::settings_shell::{Positions, SavedPosition};
use super::{Auth, Place, RetainedNewCode, RetainedPrimary, View, Workspace};
use crate::windows::retention::Identity;
use gpui_kit::{App, AppContext as _, Context, Pixels, Point, Window, px};
use nexus_desktop_resources::page::{ResourcesPage, Tab as ResourcesTab};
use std::collections::HashMap;

mod journal;
pub(super) use journal::Journal;

pub(super) struct Retained {
    places: Vec<Place>,
    at: usize,
    positions: Positions,
    sources: HashMap<usize, Source>,
    pending_field: Option<&'static str>,
}
pub(super) struct ScrollRestore {
    epoch: u64,
    at: usize,
    place: Place,
    scope: Option<(String, String, String)>,
    identity: Option<Identity>,
    offset: Point<Pixels>,
    scheduled: bool,
}
impl Workspace {
    pub(super) fn rebind_navigation_settings(
        &mut self,
        section: super::SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.org_scope.account(cx).map(|account| {
            (
                self.gateway.url().to_string(),
                account.org.clone(),
                account.email.clone(),
            )
        });
        let preserve = scope.is_some() && self.settings.shell.account_scope == scope;
        let field = self.settings.shell.fields.pending_target();
        if preserve {
            self.remember_settings_position();
        }
        let restoring = self.journal.restoring;
        self.journal.restoring = true;
        self.open_settings(section, window, cx);
        self.journal.restoring = restoring;
        if let Some(field) = field {
            self.cancel_navigation_restore();
            self.settings.shell.fields.request(field);
            cx.notify();
        } else if preserve {
            self.restore_settings_position(self.journal.at, window, cx);
        }
    }

    pub(crate) fn discard_private_terminals(&mut self, cx: &mut Context<Self>) {
        self.revoke_gateway_chat(cx);
        self.gateway_account_authority = None;
        self.pending_account_authority = None;
        if self.terminal_identity.is_some() {
            self.clear_navigation();
        }
        self.side.clear_files(false, cx);
        self.side.clear_commands(false, cx);
        self.side.clear_browsers(cx);
        self.side.clear_side_chats(cx);
        self.side.clear_private_terminals();
        self.terminal_identity = None;
    }

    /// Called after native closure, while the registry still owns this Workspace.
    pub(crate) fn retain_primary_terminals(&mut self, cx: &mut Context<Self>) -> Option<RetainedPrimary> {
        let identity = self.terminal_identity.clone()?;
        if !matches!(self.auth, Auth::SignedIn)
            || !identity.matches_credential(self.gateway.url(), self.gateway.marker().as_deref())
        {
            return None;
        }
        let execution = self.retain_gateway_chat(cx);
        let navigation = self.retain_navigation();
        Some(RetainedPrimary {
            identity,
            execution,
            navigation,
            new_code: matches!(self.view, View::NewCode).then(|| RetainedNewCode {
                project: self.code_form.project.clone(),
                source: self
                    .code_form
                    .project
                    .as_ref()
                    .and_then(|id| self.route_source(&Place::Code(id.clone()))),
                plain: self.code_form.plain,
                cloud: self.cloud_ui.on,
            }),
            terminals: self.retain_private_terminals(cx),
        })
    }

    pub(super) fn restore_primary_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(identity) = self.terminal_identity.as_ref() else {
            return false;
        };
        let Some(saved) = crate::windows::take_primary_terminals(window.window_handle().window_id(), identity, cx)
        else {
            return false;
        };
        self.apply_primary_retained(saved, window, cx)
    }

    pub(super) fn apply_primary_retained(
        &mut self,
        saved: RetainedPrimary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.terminal_identity.as_ref() != Some(&saved.identity)
            || !saved
                .identity
                .matches_credential(self.gateway.url(), self.gateway.marker().as_deref())
        {
            return false;
        }
        let explicit = self.journal.explicit;
        let selected = self.adopt_gateway_chat(saved.execution, window, cx);
        // Account readiness adopts a parked journal internally. Its explicit visit must not cancel
        // a Return queued before the first Account; a later real user visit still clears that ticket.
        let browser_return = self.returns.browser.take();
        let files_return = self.returns.files.take();
        let commands_return = self.returns.commands.take();
        self.restore_navigation(saved.navigation, saved.new_code, window, cx);
        self.returns.browser = browser_return;
        self.returns.files = files_return;
        self.returns.commands = commands_return;
        if !explicit {
            self.restore_gateway_selection(selected, window, cx);
        }
        self.restore_private_terminals(saved.terminals, window, cx);
        true
    }
    pub(super) fn navigation_settings_offset(&self) -> Point<Pixels> {
        if let Some(restore) = &self.journal.scroll {
            if restore.epoch == self.journal.epoch
                && restore.at == self.journal.at
                && self.journal.places.get(restore.at) == Some(&restore.place)
                && self.terminal_identity == restore.identity
                && self.settings.shell.account_scope == restore.scope
            {
                return restore.offset;
            }
        }
        self.settings.scroll.offset()
    }

    pub(super) fn accept_navigation_identity(&mut self, account: &crate::gateway::Account, cx: &mut Context<Self>) {
        let identity = self.current_identity(account);
        if self.terminal_identity != identity {
            self.discard_private_terminals(cx);
        }
        super::browser_detach::identity_changed(identity.as_ref(), cx);
        super::files_detach::identity_changed(identity.as_ref(), cx);
        super::commands_detach::identity_changed(identity.as_ref(), cx);
        self.terminal_identity = identity;
    }

    /// Every change of the main view goes through here. A native page left behind stops with it, and so do
    /// Settings' views: their refresh timers end with the view. The checks run on every change, so a move
    /// between two pages or two Settings sections keeps what the caller just built. The kept Assistant page learns
    /// whether the person looks at it (`assistant.rs`).
    pub(super) fn set_view(&mut self, next: View, cx: &mut Context<Self>) {
        // A rewrite of a message held behind one on its way ends with its view, and its hold lets the queue go. The
        // machine may have answered meanwhile, so no event is coming: the next held message goes now
        // (`outgoing.rs`).
        let held = match &self.view {
            View::Code(view)
                if view
                    .dock
                    .queued_edit
                    .as_ref()
                    .and_then(|edit| edit.waiting())
                    .map(|(_, place)| place)
                    == Some(super::queued_edit::WaitingPlace::Machine) =>
            {
                Some(view.id.clone())
            }
            _ => None,
        };
        // Menus and popovers retain Board. Only actual navigation leaves the conversation.
        self.org_scope.board_active = false;
        self.view = next;
        if let Some(session) = held {
            self.flush_held_outgoing(&session, cx);
        }
        // A voice call ends with its view: New session's, or its session's (`session_voice.rs`).
        let open = super::session_voice::place_of(&self.view);
        self.code_state.voice.end_unless(open.as_ref(), cx);
        // Leaving New session forgets the section its "+" named: a session started later goes to its project.
        if !matches!(self.view, View::NewCode) {
            self.groups.section_pending = None;
        }
        // A session opened is the one picked in the sidebar: the project just made stops being picked, so its head is
        // not filled as well (`sidebar.rs`).
        if matches!(self.view, View::Code(_)) && self.org_scope.projects_mode.read(cx).made().is_some() {
            self.org_scope.projects_mode.update(cx, |mode, _| mode.set_made(None));
        }
        self.tell_assistant_viewing(cx);
        if !matches!(self.view, View::Page(_)) {
            self.native_page = None;
        }
        if !matches!(self.view, View::Settings(_)) {
            self.settings.shell.account_ctx = None;
            self.settings.shell.views.clear();
        }
        // The Library's reader ends with the Library; a page it showed goes on in the Workbench there.
        if !matches!(self.view, View::Library) {
            self.library.reader = None;
        }
        // Another session is open: ask who controlled it (`controlled_from.rs`).
        self.probe_controlled_from(cx);
        // Another session or the New session form: its host's plans (`plan_probe.rs`).
        self.probe_plans_in_view(cx);
        // Chatting or idle, and the Team sessions view's own poll (`team_presence.rs`).
        self.team_presence_changed(cx);
        // The chat opened on a `/` already typed lists its skills (`chat_skills.rs`).
        self.read_chat_skills(cx);
        // What the person looks at, so its session is not notified (`seen.rs`), and the sub-agent its transcript shows
        // (`agents_tool.rs`).
        self.viewing_changed(cx);
        self.agent_focus_changed(cx);
    }

    pub(super) fn cancel_navigation_restore(&mut self) {
        self.journal.cancel_restore();
        self.settings.shell.fields.clear();
    }
    pub(super) fn clear_navigation(&mut self) {
        self.cancel_navigation_restore();
        self.journal.clear();
        self.settings.shell.positions.clear();
        self.settings.shell.account_scope = None;
        self.settings.shell.query_text.clear();
        self.settings.shell.searching = false;
        self.settings.shell.selected = 0;
    }
    pub(super) fn navigation_allowed(&self) -> bool {
        !self.journal.retired
            && self.terminal_identity.as_ref().is_none_or(|identity| {
                identity.matches_credential(self.gateway.url(), self.gateway.marker().as_deref())
            })
    }
    pub(super) fn route_source(&self, place: &Place) -> Option<Source> {
        let (Place::Code(id) | Place::Pull(id)) = place else {
            return None;
        };
        if let Some(machine) = self
            .machine_source
            .machine_of(id)
            .or_else(|| self.cloud_machine_of_session(id).map(|cloud| cloud.id.clone()))
        {
            return Some(Source::Machine(machine));
        }
        if let Some(code) = &self.code
            && code.is_local_session(id)
        {
            let (data, _) = code.store_source();
            return Some(Source::Local {
                data: data.to_path_buf(),
                scope: nexus_workbench::session_scope::SessionScope::local_text().into(),
            });
        }
        if let Some(runner) = &self.runner {
            let (data, scope) = runner.store_source();
            return Some(Source::Local { data, scope });
        }
        Some(Source::Local {
            data: crate::paths::data_dir()?,
            scope: self.code_scope.clone()?,
        })
    }
    pub(super) fn retain_navigation(&mut self) -> Retained {
        self.remember_settings_position();
        let pending_field = self.settings.shell.fields.pending_target();
        self.cancel_navigation_restore();
        let (places, at, sources) = self.journal.retire();
        Retained {
            places,
            at,
            positions: std::mem::take(&mut self.settings.shell.positions),
            sources,
            pending_field,
        }
    }
    pub(super) fn restore_navigation(
        &mut self,
        saved: Retained,
        form: Option<RetainedNewCode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A tray/deep-link/user route already opened in this replacement outranks its parked route.
        let explicit = self.journal.explicit.then(|| self.journal.current().cloned()).flatten();
        let explicit_position = matches!(self.view, View::Settings(_)).then(|| {
            (
                self.settings.shell.account_scope.clone(),
                (
                    self.settings.scroll.offset(),
                    self.settings.shell.query_text.clone(),
                    self.settings.shell.selected,
                    self.settings.shell.searching,
                ),
            )
        });
        self.cancel_navigation_restore();
        self.journal.restore(saved.places, saved.at, saved.sources);
        self.settings.shell.positions = saved.positions;
        if let Some(explicit) = explicit {
            let restoring = self.settings.shell.restoring;
            self.settings.shell.restoring = true;
            self.visit(explicit.clone(), cx);
            self.settings.shell.restoring = restoring;
            self.open_place(explicit, window, cx);
            if let Some((scope, position)) = explicit_position {
                self.settings.shell.positions.insert((scope, self.journal.at), position);
            }
            return;
        }
        self.journal.restoring = true;
        self.open_navigation_place(window, cx);
        if matches!(self.view, View::NewCode) {
            if let Some(form) = form {
                if form
                    .project
                    .as_ref()
                    .is_some_and(|id| form.source.as_ref() != self.route_source(&Place::Code(id.clone())).as_ref())
                {
                    self.code_form.project = None;
                    self.composer.set_note(
                        Some("The previous project's source changed. Select its project again before sending.".into()),
                        cx,
                    );
                } else {
                    self.code_form.project = form.project;
                }
                self.code_form.plain = form.plain;
                self.cloud_ui.on = form.cloud;
                self.code_form.use_project();
            }
        }
        self.journal.restoring = false;
        if let Some(field) = saved.pending_field.filter(|_| matches!(self.view, View::Settings(_))) {
            self.cancel_navigation_restore();
            self.settings.shell.fields.request(field);
            cx.notify();
        } else {
            self.restore_settings_position(self.journal.at, window, cx);
        }
    }
    pub(super) fn open_navigation_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.journal.current().cloned().unwrap_or(Place::Chat(None));
        if matches!(place, Place::Code(_) | Place::Pull(_))
            && self.journal.sources.get(&self.journal.at) != self.route_source(&place).as_ref()
        {
            self.reset_chat(cx);
            self.composer.set_note(
                Some("Reconnect to this session's original source, then open it from the sidebar.".into()),
                cx,
            );
            return;
        }
        if matches!(place, Place::Code(_) | Place::Pull(_)) && !self.journal.sources.contains_key(&self.journal.at) {
            self.reset_chat(cx);
            self.composer.edit(cx, |composer, _| {
                composer.note = Some("Open this session from the sidebar after its source reconnects.".into())
            });
            return;
        }
        self.open_place(place, window, cx);
    }
    pub(super) fn restore_navigation_settings(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::Settings(_)) || !self.navigation_allowed() {
            return;
        }
        let Some((offset, query, selected, searching)): Option<SavedPosition> = self
            .settings
            .shell
            .positions
            .get(&(self.settings.shell.account_scope.clone(), at))
            .cloned()
        else {
            return;
        };
        self.cancel_navigation_restore();
        self.settings.shell.query_text = query.clone();
        self.settings.shell.jump.set(None);
        self.settings.shell.fields.clear();
        self.settings.shell.selected = selected;
        self.settings.shell.searching = searching;
        self.settings
            .shell
            .query
            .update(cx, |state, cx| state.set_value(query, window, cx));
        self.journal.scroll = Some(ScrollRestore {
            epoch: self.journal.epoch,
            at,
            place: self.journal.places[at].clone(),
            scope: self.settings.shell.account_scope.clone(),
            identity: self.terminal_identity.clone(),
            offset,
            scheduled: false,
        });
        self.schedule_navigation_scroll(window, cx);
    }
    pub(super) fn schedule_navigation_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(restore) = self.journal.scroll.as_mut() else {
            return;
        };
        if restore.scheduled {
            return;
        }
        restore.scheduled = true;
        let epoch = self.journal.epoch;
        let weak = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                // An older frame must not even take a newer entry's restoration ticket.
                if epoch != this.journal.epoch || !this.navigation_allowed() {
                    return;
                }
                let Some(mut restore) = this.journal.scroll.take() else {
                    return;
                };
                if restore.epoch != epoch
                    || restore.at != this.journal.at
                    || this.journal.places.get(restore.at) != Some(&restore.place)
                    || this.terminal_identity != restore.identity
                    || this.settings.shell.account_scope != restore.scope
                    || !matches!(this.view, View::Settings(_))
                {
                    return;
                }
                restore.scheduled = false;
                let max = this.settings.scroll.max_offset();
                let target = Point {
                    x: restore.offset.x.max(-max.x).min(px(0.)),
                    y: restore.offset.y.max(-max.y).min(px(0.)),
                };
                let changed = this.settings.scroll.offset() != target;
                if changed {
                    this.settings.scroll.set_offset(target);
                }
                if target != restore.offset {
                    this.journal.scroll = Some(restore);
                }
                // No timer or frame loop: delayed content/resize will notify its ordinary view and
                // render schedules another attempt. User input or a new route invalidates this ticket.
                if changed {
                    cx.notify();
                }
            });
        });
    }
}

#[cfg(test)]
pub(super) mod test_backend;
#[cfg(test)]
mod tests;

/// Where a step back (`-1`) or forward (`1`) from `at` lands in a history of `len` places: none past either end.
pub(super) fn history_step(at: usize, len: usize, step: isize) -> Option<usize> {
    at.checked_add_signed(step).filter(|at| *at < len)
}

impl Workspace {
    /// Record a place visited: what was ahead of the current one is dropped, as in a browser.
    pub(super) fn visit(&mut self, place: Place, cx: &App) {
        if self.journal.restoring || !self.navigation_allowed() {
            return;
        }
        self.returns.clear();
        self.journal.explicit = true;
        self.cancel_navigation_restore();

        self.session_anchor = None;
        if self.journal.current() == Some(&place) {
            self.journal.revisit(&place, self.route_source(&place));
            return;
        }
        // Settings' scroll position stays with its entry, for a step back to it; entries ahead are dropped.
        if !self.settings.shell.restoring {
            self.remember_settings_position();
        }
        let at = self.journal.at;
        self.settings.shell.positions.retain(|(_, entry), _| *entry <= at);
        // The next launch opens here (`last_place.rs`).
        self.remember_place(&place, cx);
        let source = self.route_source(&place);
        self.journal.push(place, source);
    }

    /// Go back (`-1`) or forward (`1`) in the history.
    pub(super) fn go(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        // A row read from the Library is a step inside it: back is the list as it was.
        if step < 0 && self.library_reading() {
            self.library_back(window, cx);
            return;
        }
        let Some(at) = history_step(self.journal.at, self.journal.places.len(), step) else {
            return;
        };
        self.returns.clear();
        self.journal.explicit = true;
        self.remember_settings_position();
        self.cancel_navigation_restore();
        self.journal.at = at;
        self.journal.restoring = true;
        self.settings.shell.restoring = true;
        self.open_navigation_place(window, cx);
        self.settings.shell.restoring = false;
        self.journal.restoring = false;
        if let Some(place) = self.journal.places.get(at) {
            self.remember_place(place, cx);
        }
        self.restore_settings_position(at, window, cx);
        cx.notify();
    }

    /// Open `place` as a visit would: back and forward, and the launch's last place.
    pub(super) fn open_place(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        match place {
            Place::Chat(None) => {
                self.reset_chat(cx);
                if self.resume_live_chat(None, window, cx) {
                    return;
                }
                self.focus_composer(window, cx);
            }
            Place::Chat(Some(session)) => self.open(&session, window, cx),
            Place::Code(id) => self.open_code(&id, window, cx),
            Place::NewCode => self.open_new_code(window, cx),
            Place::Library => self.open_library(window, cx),
            Place::Inbox => self.open_inbox(window, cx),
            Place::Docs(path) => self.open_docs(path, cx),
            Place::Issues => self.open_issues(cx),
            Place::Settings(section) => self.open_settings(section, window, cx),
            Place::SettingsField(section, anchor) => self.open_settings_field(section, anchor, window, cx),
            Place::Models => self.open_models(window, cx),
            Place::Page(id) => self.open_native(id, window, cx),
            Place::Pull(id) => self.open_pull(&id, window, cx),
            Place::Resources => self.open_resources(window, cx),
        }
    }

    /// More › Resources (board M1): what sessions hold on this computer. The page owns its sampler, so leaving the
    /// view stops sampling.
    pub(super) fn open_resources(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() || matches!(self.view, View::Resources(_)) {
            return;
        }
        self.visit(Place::Resources, cx);
        self.reset_chat(cx);
        let host = super::resources_host::host(&cx.entity());
        let page = cx.new(|cx| ResourcesPage::new(host, ResourcesTab::Sessions, cx));
        self.open_chat.edit_head(cx, |head| head.set_title("Resources".into()));
        self.set_view(View::Resources(page), cx);
        cx.notify();
    }

    /// The page's ✕: back where the person came from, else New session.
    pub(super) fn close_resources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if history_step(self.journal.at, self.journal.places.len(), -1).is_some() {
            self.go(-1, window, cx);
        } else {
            self.start_new_session(window, cx);
        }
    }

    /// The agents at work on this computer now: Resources' hint in the sidebar's More menu.
    pub(super) fn working_here(&self) -> usize {
        self.projects
            .iter()
            .filter(|project| project.machine.is_none())
            .flat_map(|project| &project.sessions)
            .filter(|session| matches!(session.status, crate::models::code_sessions::Status::Running))
            .count()
    }
}
