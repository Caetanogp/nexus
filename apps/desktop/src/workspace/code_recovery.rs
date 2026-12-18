//! Code store and transcript reads: the session overview, the open session's transcript, and the recovery actions
//! when a read fails.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_code_view::nav::NavView as _;

use super::{Auth, View, Workspace};
use crate::code::CodeStore;
use crate::palette::Palette;
use std::collections::HashMap;

/// A failed local store must not hide independent server or cloud snapshots.
pub(super) fn with_remote<T>(local: Result<Vec<T>, String>, remote: Vec<T>) -> (Vec<T>, Option<String>) {
    let (mut projects, error) = match local {
        Ok(projects) => (projects, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    projects.extend(remote);
    (projects, error)
}

impl Workspace {
    pub(super) fn retry_code_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scope) = self.code_scope.clone() {
            self.open_code_scope(scope.into(), window, cx);
        } else if let Some(org) = self.org_scope.account(cx).map(|account| account.org.clone()) {
            self.open_code_store(&org, window, cx);
        }
        cx.notify();
    }

    pub(super) fn retry_code_log(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        view.error = None;
        view.loaded = false;
        self.read_code_transcript(cx);
        cx.notify();
    }

    pub(super) fn render_code_store_error(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        v_flex().size_full().justify_center().items_center().p(px(24.)).child(
            v_flex()
                .w_full()
                .max_w(px(560.))
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(18.))
                        .text_color(palette.foreground)
                        .child("Code could not start"),
                )
                .child(
                    div().text_size(px(13.)).text_color(palette.muted).child(
                        self.code_list
                            .error
                            .clone()
                            .unwrap_or_else(|| "The app's core did not answer.".into()),
                    ),
                )
                .child(
                    Button::new("code-store-retry")
                        .ghost()
                        .label("Retry")
                        .on_click(cx.listener(|this, _, window, cx| this.retry_code_store(window, cx))),
                ),
        )
    }
}

/// Reading the Code store's overview and the open session's transcript, and filing what comes back.
impl Workspace {
    pub(super) fn repick_project_after_overview(&mut self) {
        // A failed/partial discovery must not turn the retained project's route into Home.
        if !self.side.restoring_route() {
            self.repick_new_code_project();
        }
    }

    /// Files Gateway's rows into the projects on screen. A read that started before the Code store's scope moved
    /// never lands: its rows belong to another organization.
    fn gateway_tree_answered(
        &mut self,
        scope: &Option<String>,
        sessions: Option<Vec<nexus_client::sessions::Session>>,
        cx: &mut Context<Self>,
    ) {
        if &self.code_scope != scope {
            return;
        }
        self.code_state.gateway_tree.answered(sessions);
        self.learn_threads(cx);
        let mut projects = std::mem::take(&mut self.projects);
        self.code_state.gateway_tree.nest(&mut projects);
        self.projects = projects;
        // Gateway's rows may name the open cloud session's own id (`session_key.rs`), or an ending machine's rows.
        self.cloud_event(crate::session_model::Event::GatewayRows, cx);
        self.roll_up_pulls();
        self.probe_controlled_from(cx);
        cx.notify();
    }

    /// All refresh triggers share this worker: open, Stop, agent events, focus and archive navigation.
    pub(super) fn refresh_code_overview(&mut self, cx: &mut Context<Self>) {
        if !self.code_list.begin() {
            return;
        }
        let scope = self.code_scope.clone();
        let local = self.code.as_ref().map(CodeStore::reader);
        let opening_error = if local.is_none() {
            self.code_list.error.as_ref().map(ToString::to_string)
        } else {
            None
        };
        // A new background service can create its database after the first scope open. Try again when the
        // service reports a connection or a store change, even when the runner was already available.
        let pending_reader = if local.is_none() {
            scope
                .clone()
                .zip(self.runner.as_ref().map(|runner| runner.store_source().0))
        } else {
            None
        };
        let include_local = self.byo_entry() && matches!(self.auth, Auth::SignedIn);
        let machines = self.machine_source.clone();
        let only_local = self.is_local();
        // Gateway's sessions are read beside the servers' rows, at most once per READ_EVERY and only with an account:
        // a signed-out window keeps the window for the read it can make. The list never waits for them.
        let tree_gateway = (!only_local).then(|| self.account_gateway()).flatten();
        let tree_read = tree_gateway
            .filter(|_| self.code_state.gateway_tree.due(std::time::Instant::now()))
            .map(|gateway| {
                let answer = gateway.query(nexus_client::agent_routes::CLOUD_SESSIONS.into());
                let deadline = cx.background_executor().timer(crate::code::cloud_children::READ_WITHIN);
                async move {
                    match futures::future::select(Box::pin(answer), Box::pin(deadline)).await {
                        futures::future::Either::Left((Ok(answer), _)) => Some(nexus_client::sessions::rows(&answer)),
                        _ => None,
                    }
                }
            });
        let read = cx.background_executor().spawn(async move {
            let mut opening_error = opening_error;
            let mut reopened = None;
            if let Some((scope, data)) = pending_reader {
                match CodeStore::open_in(&data, scope) {
                    Ok(Some(mut store)) => {
                        if include_local {
                            store.include_local();
                        }
                        reopened = Some(store);
                    }
                    Ok(None) => {}
                    Err(error) => opening_error = Some(error),
                }
            }
            let local = local.or_else(|| reopened.as_ref().map(CodeStore::reader));
            let (projects, archived, archived_projects, children) = match local {
                Some(reader) => {
                    let (projects, archived) = reader.overview();
                    (projects, archived, reader.archived_projects(), reader.cloud_children())
                }
                None => match opening_error {
                    Some(error) => (Err(error), Ok(Vec::new()), Ok(Vec::new()), Vec::new()),
                    None => (Ok(Vec::new()), Ok(Vec::new()), Ok(Vec::new()), Vec::new()),
                },
            };
            let (mut projects, local_error) =
                with_remote(projects, if only_local { Vec::new() } else { machines.projects() });
            // A cloud child sits in its local parent's tree, not in a cloud project of its own.
            crate::code::cloud_children::adopt(&mut projects, &children, &machines.cloud());
            // One order for this computer's, the servers' and the cloud's projects; activity never moves one.
            projects.sort_by(crate::code::project_order);
            let archived = archived.map(|mut archived| {
                if !only_local {
                    archived.extend(machines.archived_sessions());
                }
                archived.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                archived
            });
            (projects, archived, archived_projects, local_error, reopened)
        });
        // Its own task: the session list on screen does not wait for it, and it files the projects when it lands.
        if let Some(tree_read) = tree_read {
            let scope = scope.clone();
            cx.spawn(async move |this, cx| {
                let sessions = tree_read.await;
                let _ = this.update(cx, |this, cx| this.gateway_tree_answered(&scope, sessions, cx));
            })
            .detach();
        }
        self.code_list.started(cx.spawn(async move |this, cx| {
            let (projects, archived, archived_projects, local_error, reopened) = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.code_scope != scope {
                    return;
                }
                // The running read has ended, so nothing below can owe another one: read the ask once here.
                let again = this.code_list.landed();
                // The tree Gateway last answered files the new list too, so a refresh between two reads keeps it.
                let mut projects = projects;
                this.code_state.gateway_tree.nest(&mut projects);
                this.projects = projects;
                // A subsession that came or went changes its parent's pull requests (`pull_rollup.rs`).
                this.roll_up_pulls();
                // A session started from a section's "+" shows there from its first listing (`sidebar_sections.rs`).
                this.claim_section_starts();
                // A folder added or a remote changed: its link to a Gateway project follows (`org_scope.rs`), and
                // the import offer looks again at what could join.
                this.link_project_folders(cx);
                this.read_linked_for_offer(cx);
                this.code_list.error = local_error.map(Into::into);
                // A project can be selected after this read started. Let the queued read validate that selection.
                if !again {
                    this.repick_project_after_overview();
                    // What the person sent a cloud session is in this list (`session_model.rs`).
                    this.cloud_listed(cx);
                }
                if let Some(store) = reopened {
                    this.code = Some(store);
                    this.read_code_transcript(cx);
                }
                if let Ok(archived) = archived {
                    this.code_list.archived = archived;
                }
                // The open session's `updated_at` may have moved (`controlled_from.rs`), and its turn ended
                // (`plan_probe.rs`).
                this.probe_controlled_from(cx);
                this.probe_plans_in_view(cx);
                // A turn that ended with Nexus commands queued runs the first (`slash.rs`).
                this.settle_due_command(cx);
                if let Ok(archived_projects) = archived_projects {
                    this.code_list.archived_projects = archived_projects;
                }
                // A leaving row's slot goes once its session is gone from the lists, or is archived or settled as
                // asked: it has folded already (`row_exit.rs`).
                let listed: HashMap<String, (bool, bool)> = this
                    .projects
                    .iter()
                    .flat_map(|project| &project.sessions)
                    .chain(&this.code_list.archived)
                    .map(|session| (session.id.clone(), (session.archived, session.settled)))
                    .collect();
                // A bot's row leaves the same way, and its delete's answer forgets it (`sidebar_bot_menu.rs`).
                let bots: Vec<String> = this
                    .org_scope
                    .bots
                    .as_ref()
                    .and_then(|bots| {
                        bots.read(cx)
                            .list()
                            .ready()
                            .map(|list| list.iter().map(|bot| bot.id.clone()).collect())
                    })
                    .unwrap_or_default();
                let reduced = cx.reduce_motion();
                // A cloud session not read yet is in no list: its machine has its row (`sidebar_machines.rs`).
                let cloud = this.cloud_ui.sessions.machines().to_vec();
                this.sidebar.edit(cx, |sidebar, cx| {
                    sidebar.row_exits.forget(
                        |id, leave| {
                            bots.iter().any(|bot| bot == id)
                                || cloud
                                    .iter()
                                    .any(|machine| machine.id == id || machine.holds_session(id))
                                || listed
                                    .get(id)
                                    .is_some_and(|&(archived, settled)| leave.still_there(archived, settled))
                        },
                        std::time::Instant::now(),
                        reduced,
                    );
                    cx.notify();
                });
                super::cloud_ending::Ending::follow(this, cx);
                this.note_seen(cx);
                // The open session's machine is known now (`seen.rs`).
                this.viewing_changed(cx);
                this.note_inbox_completion_seen(cx);
                if let View::Code(view) = &this.view
                    && !view.is_draft()
                    && let Some(title) = this.session_by_id(&view.id).map(|session| session.title.clone())
                {
                    this.open_chat.edit_head(cx, |head| head.set_title(title.into()));
                }
                this.sync_working();
                // A stop that the list now confirms lets go of "Stopping…" (`code_stop.rs`).
                this.settle_code_stops(cx);
                // A New session opened before this first read picks its row now that the projects are in.
                this.settle_new_session(cx);
                // The place the last launch ended on opens now that its session can be found.
                this.settle_last_place(cx);
                if again {
                    this.refresh_code_overview(cx);
                }
                cx.notify();
            });
        }));
    }

    /// Read and reduce the event log away from the UI thread. Changes during a read coalesce into one follow-up.
    pub(super) fn read_code_transcript(&mut self, cx: &mut Context<Self>) {
        // A read goes only where a machine routes the session (`session_key.rs`). By another id, Gateway's history and
        // the machine find no such session: the read waits for its own (`settle_open_id`), and the view says it is
        // opening meanwhile.
        let route = match &self.view {
            View::Code(view) if !view.is_draft() => self.session_key(&view.id).route().cloned(),
            _ => None,
        };
        let Some(route) = route else { return };
        let View::Code(view) = &mut self.view else { return };
        if view.reading.is_some() {
            view.read_again = true;
            return;
        }
        let id = view.id.clone();
        let scope = self.code_scope.clone();
        let machines = self.machine_source.clone();
        let machine = route.machine().map(str::to_string);
        // This computer's dev servers, or a server's or a cloud machine's through an SSH forward (`auto_preview.rs`).
        let local_preview = machine
            .as_deref()
            .is_none_or(|machine| machines.forwards_previews(machine));
        let local = self.code.as_ref().map(CodeStore::reader);
        let last_seq = view.last_seq;
        let loaded = view.loaded;
        let start = view.start;
        let older = std::mem::take(&mut view.older);
        let read = cx.background_executor().spawn(async move {
            match machine {
                Some(machine) => machines
                    .transcript(&machine, &id, older)
                    .map(|answer| answer.map(|read| (Some(read), machines.commands(&machine, &id)))),
                None => local.map(|reader| {
                    if !older && loaded && last_seq > 0 && !reader.has_events_after(&id, last_seq) {
                        Ok((None, None))
                    } else {
                        reader
                            .transcript(&id, start, older)
                            .map(|read| (Some(read), reader.commands(&id)))
                    }
                }),
            }
        });
        view.reading = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.code_scope != scope {
                    return;
                }
                this.land_code_transcript(result, local_preview, cx);
                // The working line's clock, as the read left the session (`code_view.rs`).
                this.sync_working();
            });
        }));
    }

    /// The open session's transcript read landed. What it changes shows in the Code view: it draws again, and not
    /// the views that observe the Workspace. A page or a preview it opens is the Workspace's.
    pub(super) fn land_code_transcript(
        &mut self,
        result: Option<Result<(Option<crate::code::Transcript>, Option<Vec<String>>), String>>,
        local_preview: bool,
        cx: &mut Context<Self>,
    ) {
        let View::Code(view) = &mut self.view else { return };
        // The task belongs to this view. Replacing the view drops it and cancels this callback.
        view.reading = None;
        let again = std::mem::take(&mut view.read_again);
        let cloud_session = self
            .cloud_ui
            .sessions
            .machines()
            .iter()
            .any(|machine| machine.holds_session(&view.id));
        let mut preview = None;
        match result {
            Some(Ok((Some(read), commands)))
                if !view.loaded || (read.last, read.start) != (view.last_seq, view.start) =>
            {
                if local_preview {
                    preview = view
                        .auto_browser
                        .observe(&read.signals, read.last)
                        .map(|offer| (view.id.clone(), offer));
                }
                view.commands = commands;
                view.set(read, cx);
                if view.pending.is_none() {
                    self.cloud_ui.starts.recorded(&view.id);
                }
                // A spoken turn hears its answer so far (`session_voice.rs`).
                let store = crate::stream::DraftStore::from_machine(self.machine_source.machine_of(&view.id));
                let streaming = crate::stream::text(&store, &view.id);
                self.code_state
                    .voice
                    .follow(&view.id, &view.blocks, streaming.as_deref(), cx);
                self.note_inbox_completion_seen(cx);
            }
            Some(Err(_)) if view.pending.is_some() || cloud_session => {}
            Some(Err(error)) => view.error = Some(error.into()),
            _ => {}
        }
        let offered = self.auto_open_code_page(cx);
        self.load_answer_files(cx);
        let previewed = preview.is_some();
        if let Some((thread, offer)) = preview {
            self.check_preview(thread, offer, cx);
        }
        self.stream_changed(cx);
        if again {
            self.read_code_transcript(cx);
        }
        // A session key that waited on an older page finishes its move (`code_nav.rs`).
        self.move_code(super::code_view::CodeView::nav_landed, cx);
        // A request may have arrived: its card takes the keys (`code_dock.rs`). The sub-agent shown may be in the
        // transcript now (`agents_tool.rs`).
        self.dock_request_changed(cx);
        self.agent_focus_changed(cx);
        // The Workbench follows what the agent did in the blocks (`navigation.rs`).
        self.workbench_navigation_changed(cx);
        if offered || previewed {
            cx.notify();
        } else {
            self.notify_code_view(cx);
            // The read also brings the title bar's turn cost, cache clock and commands (`title_bar.rs`).
            self.notify_title(cx);
            // And what the composer shows from it: messages on queue, the activity, reply chips. It draws cached
            // otherwise (`code_dock.rs`), so a streamed token still leaves it be.
            self.composer.view.update(cx, |_, cx| cx.notify());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_failed_local_store_keeps_cloud_projects_and_the_retry_error() {
        let (projects, error) = super::with_remote(Err("database unavailable".into()), vec!["cloud project"]);
        assert_eq!(projects, ["cloud project"]);
        assert_eq!(error.as_deref(), Some("database unavailable"));
        let (projects, error) = super::with_remote(Ok(vec!["local project"]), vec!["cloud project"]);
        assert_eq!(projects, ["local project", "cloud project"]);
        assert_eq!(error, None);
    }
}
