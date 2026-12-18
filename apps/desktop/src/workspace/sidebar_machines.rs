//! Machines in the sidebar. A project's icon says where it runs (this computer, a server, the cloud). Servers have no
//! section of their own: Settings › Servers and Add a project manage them.
//!
//! A cloud session has one place and one row, whatever its machine does: the row of a session on this computer
//! (`session_menu.rs`), in its repository's project. Its machine adds a small mark (`cloud_row_state.rs`): a quiet moon
//! while asleep (a click only opens it; the machine wakes when the person types or sends there, `cloud_view.rs`), a dot
//! when it does not answer. Before its machine is read, the row draws from what Gateway keeps ([`Unread`]), under the
//! session's own id once it is known ([`row_id`]), and it files as a read one does: in the section the person moved it
//! to, else by its repository. One whose repository has no project in the list gets a cloud project of its own, named
//! for the repository; one with no repository goes in the default section, with the empty workspace's.
//! Agent runs never wait among the chats. A machine that needs the person says so once, in the cloud strip at the foot
//! of the sidebar, with Retry.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::cloud_row_state::{self, Delivery, MachineMark, RowState, Spot};
use super::sidebar::ROW;
use super::sidebar::Sidebar;
use super::{SettingsSection, View, Workspace, glyph};
use crate::cloud::{CloudStart, CloudState, words};
use crate::code::{CodeSession, Status};
use crate::i18n::tr;
use crate::machine_view::{Action, Tone};
use crate::machines::CloudView;
use crate::pages::PageId;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use nexus_client::sessions::State;
use nexus_workbench::event::SessionAgent;

const THIS_COMPUTER: &str = crate::code::THIS_COMPUTER;

impl Workspace {
    /// Where a project runs, as its icon: a folder on this computer, a server, or the cloud. The sidebar has one list
    /// of projects, so the place is a mark on the row, not a group. A repository with copies in several
    /// places (`repo_groups.rs`) takes the repository icon, and its tooltip names them.
    pub(super) fn project_place_icon(&self, machines: &[Option<&str>], folded: bool, palette: Palette) -> AnyElement {
        let mut places: Vec<(Lucide, String)> = Vec::new();
        for machine in machines {
            let place = self.place_of(*machine, folded);
            if !places.iter().any(|(_, name)| *name == place.1) {
                places.push(place);
            }
        }
        let (icon, tip): (Lucide, SharedString) = match places.as_slice() {
            [] => (Lucide::Folder, THIS_COMPUTER.into()),
            [(icon, name)] => (*icon, name.clone().into()),
            several => (
                Lucide::FolderGit2,
                several
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into(),
            ),
        };
        div()
            .id("place")
            .flex()
            .child(glyph(icon, palette.icon))
            .tip_status(tip)
            .into_any_element()
    }

    /// One place's icon and name.
    pub(super) fn place_of(&self, machine: Option<&str>, folded: bool) -> (Lucide, String) {
        match machine {
            Some(id) if self.cloud_ui.sessions.machines().iter().any(|machine| machine.id == id) => {
                (Lucide::Cloud, tr("Cloud").to_string())
            }
            Some(id) => {
                let name = self
                    .servers
                    .iter()
                    .find(|server| server.id == id)
                    .map(|server| server.name.to_string())
                    .unwrap_or_else(|| tr("a server").to_string());
                (Lucide::Server, tr("On {name}").replace("{name}", &name))
            }
            None if folded => (Lucide::Folder, THIS_COMPUTER.into()),
            None => (Lucide::FolderOpen, THIS_COMPUTER.into()),
        }
    }

    /// The cloud machine session `id` runs on, when it was read from one or it is a cloud child.
    pub(super) fn cloud_machine_running(&self, id: &str) -> Option<&CloudView> {
        let machine = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .find(|session| session.id == id)?
            .machine
            .as_deref()?;
        self.cloud_ui
            .sessions
            .machines()
            .iter()
            .find(|cloud| cloud.id == machine)
    }

    /// Whether `session` runs on a cloud machine but sits in a project on this computer: a cloud child filed under
    /// its local parent (`code::cloud_children`).
    pub(super) fn cloud_child_in_local_tree(&self, session: &crate::code::CodeSession) -> bool {
        session.parent.is_some()
            && session.machine.is_some()
            && self
                .projects
                .iter()
                .any(|project| project.machine.is_none() && project.id == session.project_id)
    }

    /// The open session's cloud children, as its agent tree shows them: each with its machine's sleep.
    pub(super) fn outside_children(&self, parent: &str) -> Vec<nexus_workbench::crew_fold::OutsideChild> {
        self.projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.parent.as_deref() == Some(parent) && self.cloud_child_in_local_tree(session))
            .map(|session| nexus_workbench::crew_fold::OutsideChild {
                id: session.id.clone(),
                title: session.title.clone(),
                agent: session.agent,
                model: session.model.clone(),
                status: nexus_workbench::crew_fold::linked_status(session.activity.status),
                started_at: session.created_at,
                asleep: self
                    .cloud_machine_running(&session.id)
                    .is_some_and(|machine| words::is_asleep(&machine.info)),
            })
            .collect()
    }

    /// Cloud machines whose own session is not listed yet (the app just started, the session is being made, or the app
    /// could not reach them). A machine that answers with its project but no session in it still counts.
    fn unread_cloud_machines(&self) -> impl Iterator<Item = &CloudView> {
        let listed: std::collections::HashSet<&str> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&self.code_list.archived)
            .filter_map(|session| session.machine.as_deref())
            .collect();
        self.cloud_ui
            .sessions
            .machines()
            .iter()
            .filter(move |machine| !listed.contains(machine.id.as_str()))
    }

    /// Those whose session clones the repository `key`; with no key, those whose repository has no project in the list.
    /// One that shows in a section ([`Self::unread_section`]) is in neither.
    fn unread_cloud_machines_in(&self, key: Option<&str>, cx: &App) -> Vec<&CloudView> {
        self.unread_cloud_machines()
            .filter(|machine| {
                let repo = self.machine_repo_key(machine);
                self.unread_section(self.row_id(machine), repo.as_deref()).is_none()
                    && self.files_in(repo.as_deref(), key, cx)
            })
            .collect()
    }

    /// The section an unread session shows in, the one it has once its machine is read (`session_sections::split`): the
    /// one the person moved it to, else the default one when it works on no repository (`key`).
    fn unread_section(&self, id: &str, key: Option<&str>) -> Option<&str> {
        let groups = &self.groups.groups;
        groups
            .section_of(id)
            .or_else(|| groups.default_section().filter(|_| key.is_none()))
            .map(|section| section.id.as_str())
    }

    /// The cloud sessions not listed yet that show in a section, by the section's id.
    pub(super) fn unread_by_section(&self) -> std::collections::HashMap<String, Vec<CodeSession>> {
        let own = self.starting_machines();
        let unread = self
            .unread_cloud_machines()
            .filter(|machine| !own.contains(&machine.id.as_str()))
            .filter_map(|machine| Some((self.machine_repo_key(machine), self.unread_session(machine)?)));
        let starting = self.starting_sessions().into_iter().map(|one| (one.key, one.session));
        let mut sections = std::collections::HashMap::<String, Vec<CodeSession>>::new();
        for (key, session) in starting.chain(unread) {
            if let Some(section) = self.unread_section(&session.id, key.as_deref()) {
                sections.entry(section.to_string()).or_default().push(session);
            }
        }
        sections
    }

    /// Whether a session on repository `repo` files under `key`; with no key, among the repositories with no project in
    /// the list. In Gateway mode a repository a Gateway project lists files in that project's group.
    fn files_in(&self, repo: Option<&str>, key: Option<&str>, cx: &App) -> bool {
        match (repo, key) {
            (_, Some(key)) => repo == Some(key),
            (None, None) => false,
            (Some(repo), None) => {
                !self
                    .projects
                    .iter()
                    .any(|project| super::repo_groups::repo_key(&project.remotes).as_deref() == Some(repo))
                    && !self.gateway_view(cx).is_some_and(|gateway| gateway.lists(repo))
            }
        }
    }

    /// The new cloud sessions on their way from this window, newest first: each one's draft id, its start, and why it
    /// failed.
    fn cloud_starts(&self) -> Vec<(&str, &CloudStart, Option<&str>)> {
        let open = match &self.view {
            View::Code(view) if view.is_draft() => view.pending.as_ref().and_then(|pending| {
                let start = pending.cloud.as_ref()?;
                Some((view.id.as_str(), start, pending.failed.as_deref()))
            }),
            _ => None,
        };
        let mut starts: Vec<_> = self
            .cloud_ui
            .starts
            .iter()
            .map(|one| {
                open.filter(|(draft, ..)| *draft == one.draft).unwrap_or((
                    &one.draft,
                    &one.start,
                    one.failed.as_deref(),
                ))
            })
            .collect();
        if let Some(open) = open
            && !starts.iter().any(|(draft, ..)| *draft == open.0)
        {
            starts.insert(0, open);
        }
        starts
    }

    /// The machines of [`Self::cloud_starts`]: the starts' own rows stand for them.
    fn starting_machines(&self) -> Vec<&str> {
        self.cloud_starts()
            .into_iter()
            .filter_map(|(_, start, _)| Some(self.start_machine(start)?.id.as_str()))
            .collect()
    }

    /// The machine Gateway made for `start`, once it answered.
    fn start_machine(&self, start: &CloudStart) -> Option<&CloudView> {
        self.cloud_machine_of_session(&start.machine_session()?)
    }

    /// Gateway's own row for `machine`'s session, as the app last read it.
    fn gateway_session(&self, machine: &CloudView) -> Option<&nexus_client::sessions::Session> {
        let id = machine.info.session_id.as_deref()?;
        self.code_state.gateway_tree.rows().iter().find(|row| row.id == id)
    }

    /// The repository `machine`'s session clones: as this device saved it, else as Gateway's row names it. A machine
    /// that Gateway's sync adds has no saved repository, and its session still belongs in its repository's project.
    fn machine_repo(&self, machine: &CloudView) -> Option<String> {
        machine
            .info
            .repo
            .clone()
            .filter(|repo| !repo.is_empty())
            .or_else(|| self.gateway_session(machine)?.repo.clone())
    }

    /// [`Self::machine_repo`], keyed as `repo_groups::repo_key`.
    fn machine_repo_key(&self, machine: &CloudView) -> Option<String> {
        let repo = self.machine_repo(machine)?;
        super::repo_groups::repo_key(std::slice::from_ref(&repo))
    }

    /// The id `machine`'s session has there (`t_…`), as [`crate::session_key::own_thread`] finds it: its start learned
    /// it, Gateway names it, or the machine lists it as its one session with no parent.
    pub(super) fn machine_thread(&self, machine: &CloudView) -> Option<&str> {
        let known = self
            .cloud_ui
            .sessions
            .machines()
            .iter()
            .find(|one| one.id == machine.id)?;
        let listed = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.machine.as_deref() == Some(known.id.as_str()))
            .map(|session| (session.id.as_str(), session.parent.is_none()));
        crate::session_key::own_thread(
            known.info.thread_id.as_deref(),
            self.gateway_session(known).and_then(|row| row.thread_id.as_deref()),
            listed,
        )
    }

    /// Gateway's row for session `id`, by Gateway's id (`cs_…`) or its own on its machine (`t_…`), as the app last read
    /// it. It names an earlier session of a machine that now runs a later one.
    pub(super) fn gateway_row(&self, id: &str) -> Option<&nexus_client::sessions::Session> {
        let rows = self.code_state.gateway_tree.rows();
        rows.iter()
            .find(|row| row.id == id)
            .or_else(|| rows.iter().find(|row| row.thread_id.as_deref() == Some(id)))
    }

    /// The id cloud session `id` has on its machine (`t_…`): its machine's latest session's, as [`Self::machine_thread`]
    /// finds it, else the one Gateway's row names for an earlier session there. None while nothing names it yet.
    pub(super) fn cloud_thread(&self, id: &str) -> Option<&str> {
        match self.machine_holding(id) {
            Some(machine) => self.machine_thread(machine),
            None => self
                .gateway_row(id)?
                .thread_id
                .as_deref()
                .filter(|thread| !thread.trim().is_empty()),
        }
    }

    /// The id an unread session's row has: its own on its machine (`t_…`) once known ([`Self::machine_thread`]), so
    /// its section, its history and its row once read are the same session's. Until then Gateway's (`cs_…`), or the
    /// machine's when it has no session. A row opened by an id the machines cannot route yet neither reads nor sends
    /// ([`Self::session_key`]) until they can.
    fn row_id<'a>(&'a self, machine: &'a CloudView) -> &'a str {
        self.machine_thread(machine)
            .or(machine.info.session_id.as_deref())
            .unwrap_or(&machine.id)
    }

    /// Keeps the id Gateway names for each cloud session started on another device with its machine's setting, as a
    /// start here does: the session opens by it while its machine sleeps.
    pub(super) fn learn_threads(&self, cx: &App) {
        let learned: Vec<(String, String)> = self
            .cloud_ui
            .sessions
            .machines()
            .iter()
            .filter(|machine| machine.info.thread_id.is_none())
            .filter_map(|machine| Some((machine.id.clone(), self.gateway_session(machine)?.thread_id.clone()?)))
            .collect();
        if let Some(cloud) = self.machine_source.cloud_machines().filter(|_| !learned.is_empty()) {
            // It writes the settings file.
            cx.background_executor()
                .spawn(async move {
                    for (machine, thread) in learned {
                        cloud.remember_thread(&machine, &thread);
                    }
                })
                .detach();
        }
    }

    fn cloud_machine(&self, session: &CodeSession) -> Option<&CloudView> {
        let id = session.machine.as_deref()?;
        self.cloud_ui
            .sessions
            .machines()
            .iter()
            .find(|machine| machine.id == id)
    }

    /// Whether `id` names `session`. A cloud session goes by Gateway's id (`cs_…`) until its own there (`t_…`) is known,
    /// and by its draft's while this window starts it: an open view, a message on its way and a place in the list keep
    /// to it through each.
    pub(super) fn names_session(&self, id: &str, session: &CodeSession) -> bool {
        if id == session.id {
            return true;
        }
        let Some(machine) = self.cloud_machine(session) else {
            return false;
        };
        let thread = self.machine_thread(machine);
        let named = machine.info.session_id.as_deref() == Some(id)
            || thread == Some(id)
            || self
                .cloud_starts()
                .iter()
                .any(|(draft, start, _)| *draft == id && start.is_session(&session.id));
        let listed = || {
            self.projects
                .iter()
                .flat_map(|project| &project.sessions)
                .filter(|one| one.machine == session.machine)
        };
        named
            && (machine.info.session_id.as_deref() == Some(session.id.as_str())
                || cloud_row_state::is_machines_own(thread, session, listed()))
    }

    /// Whether `session` is the one on screen.
    pub(super) fn session_open(&self, session: &CodeSession) -> bool {
        matches!(&self.view, View::Code(open) if self.names_session(&open.id, session))
    }

    /// The other ids cloud session `session` goes by ([`Self::names_session`]).
    pub(super) fn other_ids(&self, session: &CodeSession) -> Vec<String> {
        let Some(machine) = self.cloud_machine(session) else {
            return Vec::new();
        };
        [machine.info.session_id.as_deref(), self.machine_thread(machine)]
            .into_iter()
            .flatten()
            .chain(self.cloud_starts().into_iter().map(|(draft, ..)| draft))
            .filter(|id| *id != session.id && self.names_session(id, session))
            .map(str::to_string)
            .collect()
    }

    /// Every id a row of `machine` can have now: the sessions read from it, and its own session before that.
    pub(super) fn machine_rows(&self, machine: &str) -> Vec<String> {
        let mut rows: Vec<String> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.machine.as_deref() == Some(machine))
            .map(|session| session.id.clone())
            .collect();
        if let Some(view) = self.cloud_ui.sessions.machines().iter().find(|view| view.id == machine) {
            let own = [
                Some(view.id.as_str()),
                view.info.session_id.as_deref(),
                self.machine_thread(view),
            ];
            let drafts = self
                .cloud_starts()
                .into_iter()
                .filter(|(_, start, _)| self.start_machine(start).is_some_and(|made| made.id == machine))
                .map(|(draft, ..)| draft);
            rows.extend(own.into_iter().flatten().chain(drafts).map(str::to_string));
        }
        rows
    }

    /// `order`, a project's saved order, with each cloud session under the id its row has now.
    pub(super) fn order_by_row(&self, order: &[String], sessions: &[&CodeSession]) -> Vec<String> {
        let cloud: Vec<(&str, Vec<String>)> = sessions
            .iter()
            .filter(|session| session.machine.is_some())
            .map(|session| (session.id.as_str(), self.other_ids(session)))
            .collect();
        order
            .iter()
            .map(|id| {
                cloud
                    .iter()
                    .find(|(_, others)| others.contains(id))
                    .map_or_else(|| id.clone(), |(row, _)| row.to_string())
            })
            .collect()
    }

    /// What the machine adds to `session`'s row (`cloud_row_state.rs`), over its `own` mark. None for a session on this
    /// computer or a server.
    pub(super) fn cloud_row_state(&self, session: &CodeSession, own: Status) -> Option<RowState> {
        let machine = self.cloud_machine(session);
        let delivery = self.cloud_delivery(session, machine);
        if machine.is_none() && delivery == Delivery::None {
            return None;
        }
        Some(cloud_row_state::row_state(machine, &delivery, own, now_ms()))
    }

    /// What the person sent to `session` and is still on its way.
    fn cloud_delivery(&self, session: &CodeSession, machine: Option<&CloudView>) -> Delivery {
        if let Some((_, start, failed)) = self
            .cloud_starts()
            .into_iter()
            .find(|(draft, start, _)| session.id == *draft || start.is_session(&session.id))
        {
            return match failed {
                Some(error) => Delivery::StartFailed(error.to_string()),
                None if start.run.reconnecting() => Delivery::Reconnecting,
                None => Delivery::Starting,
            };
        }
        let Some(machine) = machine else {
            return Delivery::None;
        };
        if self
            .cloud_ui
            .sessions
            .sent_to()
            .any(|id| self.names_session(id, session))
        {
            return Delivery::Sending;
        }
        // Started elsewhere, or before the app was opened: Gateway says where it is.
        if self.session_by_id(&session.id).is_none()
            && let Some(row) = self.gateway_session(machine)
        {
            match row.state {
                State::Failed => {
                    let error = row.error.clone().filter(|error| !error.is_empty());
                    return Delivery::StartFailed(error.unwrap_or_else(|| "The session failed.".into()));
                }
                State::Starting if row.thread_id.is_none() && !words::is_asleep(&machine.info) => {
                    return Delivery::Starting;
                }
                _ => {}
            }
        }
        Delivery::None
    }

    /// How `session`'s row opens and what it offers.
    pub(super) fn row_kind(&self, session: &CodeSession) -> RowKind {
        if self.cloud_starts().iter().any(|(draft, ..)| *draft == session.id) {
            return RowKind::Starting;
        }
        match self.cloud_machine(session) {
            Some(_) if self.session_by_id(&session.id).is_some() => RowKind::Listed,
            Some(machine) if machine.id == session.id => RowKind::NoSession,
            Some(_) => RowKind::Unread,
            None => RowKind::Listed,
        }
    }

    /// Whether the app knows which agent runs `session`: not before Gateway's list is read.
    pub(super) fn agent_known(&self, session: &CodeSession) -> bool {
        match self.row_kind(session) {
            RowKind::Listed | RowKind::Starting => true,
            RowKind::Unread | RowKind::NoSession => self
                .cloud_machine(session)
                .and_then(|machine| self.gateway_session(machine)?.agent.as_deref())
                .and_then(SessionAgent::parse)
                .is_some(),
        }
    }

    /// Whether cloud session `session` is in a Gateway project's group, where the cloud is the default place.
    pub(super) fn in_gateway_group(&self, session: &CodeSession, cx: &App) -> bool {
        self.gateway_view(cx).is_some_and(|gateway| {
            gateway.session_here(&session.id).is_some()
                || self
                    .cloud_machine(session)
                    .and_then(|machine| self.machine_repo_key(machine))
                    .is_some_and(|repo| gateway.lists(&repo))
        })
    }

    /// A click on the row of a session not listed yet.
    pub(super) fn open_unread(&mut self, session: &str, kind: RowKind, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            // A machine made before sessions had their own.
            RowKind::NoSession => self.open_settings(SettingsSection::Page(PageId::Cloud), window, cx),
            RowKind::Listed | RowKind::Unread | RowKind::Starting => self.open_cloud_session(session, window, cx),
        }
    }

    /// The session of a machine not read yet, from what Gateway keeps, for the row every session has.
    fn unread_session(&self, machine: &CloudView) -> Option<CodeSession> {
        let mut session =
            super::session_menu_offer::cloud_stand_in(self.row_id(machine), machine, &cloud_title(machine))?;
        if let Some(row) = self.gateway_session(machine) {
            if let Some(agent) = row.agent.as_deref().and_then(SessionAgent::parse) {
                session.agent = agent;
            }
            session.model = row.model.clone();
        }
        Some(session)
    }

    /// The sessions this window starts now, each with its repository and that repository's key. None for one its
    /// machine lists already.
    fn starting_sessions(&self) -> Vec<StartingSession> {
        self.cloud_starts()
            .into_iter()
            .filter_map(|(draft, start, _)| self.starting_session(draft, start))
            .collect()
    }

    fn starting_session(&self, draft: &str, start: &CloudStart) -> Option<StartingSession> {
        let machine = self.start_machine(start);
        let listed = |id: &str| self.session_by_id(id).is_some();
        if start.thread().is_some_and(|thread| listed(&thread)) {
            return None;
        }
        // Gateway's id as soon as it is known, open or not. The sidebar holds its rows by id under the pointer
        // (`sidebar_hold.rs`), so an id that changed with the view would take the row out and slide it back in.
        let id = machine
            .and_then(|machine| machine.info.session_id.as_deref())
            .unwrap_or(draft);
        let mut session = super::session_menu_offer::stand_in(id, &words::session_title(&start.new.text))?;
        session.machine = machine.map(|machine| machine.id.clone());
        session.agent = start.new.agent;
        session.model = start.new.model.clone();
        let key = start
            .repo_url()
            .and_then(|repo| super::repo_groups::repo_key(&[repo.to_string()]));
        Some(StartingSession {
            repo: start.repo.clone(),
            key,
            session,
        })
    }

    /// A group's cloud sessions not listed yet: those on one of `keys`. `known`: the group lists a session already.
    pub(super) fn unread_in(&self, keys: &[String], known: bool, cx: &App) -> Unread {
        let starting: Vec<CodeSession> = self
            .starting_sessions()
            .into_iter()
            .filter(|one| one.key.as_ref().is_some_and(|key| keys.contains(key)))
            .map(|one| one.session)
            .collect();
        let own = self.starting_machines();
        let machines: Vec<&CloudView> = keys
            .iter()
            .flat_map(|key| self.unread_cloud_machines_in(Some(key), cx))
            .filter(|machine| !own.contains(&machine.id.as_str()))
            .collect();
        let waiting = cloud_row_state::waiting(machines.iter().copied(), known || !starting.is_empty());
        let rows = waiting.rows.iter().filter_map(|ix| self.unread_session(machines[*ix]));
        Unread {
            waiting: machines.len() - waiting.rows.len(),
            skeleton: waiting.skeleton,
            failed: waiting
                .failed
                .iter()
                .map(|ix| (machines[*ix].id.clone(), machines[*ix].info.state == CloudState::Failed))
                .collect(),
            sessions: starting.into_iter().chain(rows).collect(),
        }
    }

    /// `listed`, a group's sessions, with its unread ones in their places (`cloud_row_state::place_unread`).
    pub(super) fn with_unread<'a>(
        &self,
        listed: Vec<&'a CodeSession>,
        unread: &'a [CodeSession],
    ) -> Vec<&'a CodeSession> {
        if unread.is_empty() {
            return listed;
        }
        let rows = self.code_state.gateway_tree.rows();
        let rank = |session: &CodeSession| {
            rows.iter()
                .position(|row| row.id == session.id || row.thread_id.as_deref() == Some(session.id.as_str()))
        };
        let placed = unread.iter().map(|session| {
            let sent = matches!(
                self.cloud_delivery(session, self.cloud_machine(session)),
                Delivery::Sending | Delivery::Starting | Delivery::Reconnecting
            );
            let spot = match rank(session) {
                _ if sent => Spot::Top,
                Some(rank) => Spot::Ranked(rank),
                None => Spot::End,
            };
            (session, spot)
        });
        cloud_row_state::place_unread(listed, placed, rank)
    }

    /// What a group shows for the cloud sessions it has no name for: one grey row while it knows no session at all, and
    /// one line with Retry for those that could not be read.
    pub(super) fn render_unnamed(
        &self,
        group: &str,
        unread: &Unread,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use super::gateway_rows::{bar, quiet};
        let mut rows = Vec::new();
        if unread.skeleton {
            rows.push(
                h_flex()
                    .debug_selector(|| "cloud-skeleton".into())
                    .h(px(ROW))
                    .pl(px(super::sidebar::SESSION_INDENT))
                    .pr(px(8.))
                    .gap(px(8.))
                    .child(bar(112., 8., palette))
                    .child(div().flex_1())
                    .child(bar(20., 8., palette))
                    .into_any_element(),
            );
        }
        if !unread.failed.is_empty() {
            let failed = unread.failed.clone();
            rows.push(
                quiet(
                    SharedString::from(format!("cloud-failed-{group}")),
                    Lucide::X,
                    palette.status_failed,
                    palette,
                )
                .debug_selector(|| "cloud-failed".into())
                .h(px(ROW))
                .pl(px(super::sidebar::SESSION_INDENT))
                // One row: the sentence gives way, Retry always shows.
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(tr("Couldn't load cloud sessions.")),
                )
                .child(
                    div()
                        .flex_none()
                        .id(SharedString::from(format!("cloud-failed-retry-{group}")))
                        .text_color(palette.foreground)
                        .cursor_pointer()
                        .child(tr("Retry"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            for (id, failed) in &failed {
                                let retried = match crate::cloud::get() {
                                    Some(cloud) if *failed => cloud.retry(id),
                                    _ => crate::machines::get().reconnect(id),
                                };
                                if let Err(error) = retried {
                                    eprintln!("nexus-desktop: Retry on cloud machine {id} failed: {error}");
                                }
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// Cloud projects: cloud sessions whose repository has no project in the list, one project per repository, named
    /// for it, with a cloud for its icon. Agent runs stay in projects, never among the chats. Sessions with no known
    /// repository share one project named "Cloud".
    pub(super) fn render_cloud_projects(
        &self,
        sb: &Sidebar,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let starting = self
            .starting_sessions()
            .into_iter()
            .filter(|one| self.files_in(one.key.as_deref(), None, cx))
            .map(|one| (Some(one.repo), one.session));
        let own = self.starting_machines();
        let unread: Vec<(Option<String>, CodeSession)> = self
            .unread_cloud_machines_in(None, cx)
            .into_iter()
            .filter(|machine| !own.contains(&machine.id.as_str()))
            .filter_map(|machine| Some((self.machine_repo(machine), self.unread_session(machine)?)))
            .collect();
        cloud_projects(starting.into_iter().chain(unread))
            .into_iter()
            .map(|project| self.render_cloud_project(sb, project, palette, window, cx))
            .collect()
    }

    fn render_cloud_project(
        &self,
        sb: &Sidebar,
        project: CloudProject,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("cloud-repo:{}", project.key);
        let folded = sb.folded_projects.contains(&id);
        let head = h_flex()
            .id(SharedString::from(id.clone()))
            .debug_selector(|| "cloud-project".into())
            .h(px(ROW))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .text_size(px(super::sidebar::ROW_TEXT))
            .text_color(palette.secondary)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            // It folds as a project does (`Sidebar::fold_project`): its rows close and open over `motion::UI_LONG`.
            .on_click({
                let id = id.clone();
                sb.on(move |sb, _, _, cx| {
                    let folded = sb.folded_projects.contains(&id);
                    sb.fold_project(&id, !folded, cx);
                })
            })
            .child(cloud_glyph(palette))
            .child(div().flex_1().min_w(px(0.)).truncate().child(project.name))
            .child(super::sidebar::hint(
                project
                    .sessions
                    .iter()
                    .filter(|session| !sb.row_exits.leaving(&session.id))
                    .count()
                    .to_string(),
                palette,
            ));
        let expansion = sb
            .project_fold_motion
            .get(&id)
            .copied()
            .unwrap_or_else(|| super::folder_motion::Transition::settled(if folded { 0. } else { 1. }));
        // Less what a leaving row has folded (`row_exit.rs`).
        let height = sb.row_exits.height(
            project.sessions.iter().map(|session| (session.id.as_str(), ROW)),
            std::time::Instant::now(),
            cx.reduce_motion(),
        );
        let rows: Vec<AnyElement> = if expansion.visible() {
            let now = now_ms();
            project
                .sessions
                .iter()
                .map(|session| self.render_session_row(sb, session, None, now, palette, window, cx))
                .collect()
        } else {
            Vec::new()
        };
        let rows = expansion.draw(
            div().flex_none().child(v_flex().flex_none().children(rows)),
            format!("cloud-repo-rows-{}", project.key),
            move |frame, value| {
                frame
                    .h(px(height * value))
                    .opacity(value)
                    .when(value < 1., |frame| frame.overflow_hidden())
            },
        );
        v_flex().child(head).child(rows).into_any_element()
    }

    /// The cloud machines that need the person: not asleep, and offline, failed or reconnecting. Their state shows
    /// once, at the foot of the sidebar, not on every row.
    fn troubled_cloud_machines(&self) -> Vec<&CloudView> {
        let now = now_ms();
        self.cloud_ui
            .sessions
            .machines()
            .iter()
            .filter(|machine| !words::is_asleep(&machine.info))
            // One the person ended needs nothing from them.
            .filter(|machine| !self.cloud_ui.ending.holds(&machine.id))
            .filter(|machine| troubled(&words::cloud_view(&machine.info, &machine.status, now)))
            .collect()
    }

    /// The cloud strip: "Cloud · Reconnecting…" and Retry, while a cloud machine is not connected. Nothing otherwise.
    pub(super) fn render_cloud_strip(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let troubled = self.troubled_cloud_machines();
        let first = troubled.first()?;
        let view = words::cloud_view(&first.info, &first.status, now_ms());
        let label: SharedString = match troubled.len() {
            1 => tr("Cloud · {status}").replace("{status}", &view.label).into(),
            n => tr("Cloud · {count} machines not connected")
                .replace("{count}", &n.to_string())
                .into(),
        };
        let ids: Vec<(String, bool)> = troubled
            .iter()
            .map(|machine| {
                (
                    machine.id.clone(),
                    machine.info.state == crate::cloud::CloudState::Failed,
                )
            })
            .collect();
        Some(
            h_flex()
                .id("cloud-strip")
                .mx(px(8.))
                .mt(px(4.))
                .h(px(32.))
                .px(px(8.))
                .gap(px(8.))
                .border_t_1()
                .border_color(palette.border)
                .text_xs()
                .text_color(palette.muted)
                .child(cloud_glyph(palette))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(crate::ui::tooltip::truncated("cloud-strip-label", label)),
                )
                .child(
                    side_link("cloud-strip-retry".into(), tr("Retry"), palette).on_click(cx.listener(
                        move |_, _, _, cx| {
                            for (id, failed) in &ids {
                                let _ = match crate::cloud::get() {
                                    Some(cloud) if *failed => cloud.retry(id),
                                    _ => crate::machines::get().reconnect(id),
                                };
                            }
                            cx.notify();
                        },
                    )),
                )
                .into_any_element(),
        )
    }
}

/// The row of a cloud session this window starts.
struct StartingSession {
    repo: String,
    /// The repository's key (`repo_groups::repo_key`).
    key: Option<String>,
    session: CodeSession,
}

/// A group's cloud sessions that are not listed yet.
#[derive(Default)]
pub(super) struct Unread {
    /// The ones with a row.
    pub sessions: Vec<CodeSession>,
    /// How many have none: they count in the group's head.
    pub waiting: usize,
    pub skeleton: bool,
    /// The ones that could not be read, and whether their machine failed.
    failed: Vec<(String, bool)>,
}

impl Unread {
    /// How many rows [`Workspace::render_unnamed`] draws.
    pub fn unnamed_rows(&self) -> usize {
        usize::from(self.skeleton) + usize::from(!self.failed.is_empty())
    }
}

/// How a session's row opens and what it offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowKind {
    /// In the list: every action.
    Listed,
    /// A cloud session whose machine is not read yet: what works from what Gateway keeps (`session_menu_offer.rs`).
    Unread,
    /// The draft of a session being made: it opens, and there is nothing else to act on yet.
    Starting,
    /// A machine with no session of its own.
    NoSession,
}

/// What a sleeping cloud session shows in place of its state: a small moon, "Asleep" on hover. Nothing to press.
fn asleep_mark(machine: &str, palette: Palette) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("cloud-asleep-{machine}")))
        .debug_selector({
            let machine = machine.to_string();
            move || format!("cloud-asleep-{machine}")
        })
        .flex_none()
        .child(glyph(Lucide::Moon, palette.faint).size(px(12.)))
        .tip_status(tr("Asleep"))
}

/// A cloud session's mark in place of the idle ring: where it runs, at a glance.
pub(super) fn cloud_glyph(palette: Palette) -> AnyElement {
    div()
        .debug_selector(|| "cloud-glyph".into())
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph(Lucide::Cloud, palette.faint).size(px(13.)))
        .into_any_element()
}

/// A cloud machine's state on its sessions' rows, beside their own mark: a moon while asleep, a dot when it does not
/// answer. While it wakes or connects, the session's mark says so (`cloud_row_state.rs`). The hover card names it, and
/// the cloud strip says it in words (`render_cloud_strip`).
pub(super) fn machine_state_mark(machine: &str, mark: MachineMark, palette: Palette) -> AnyElement {
    if mark == MachineMark::Asleep {
        return asleep_mark(machine, palette).into_any_element();
    }
    let id = format!("cloud-offline-{machine}");
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id)
        .size(px(12.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.)).rounded_full().bg(palette.destructive))
        .tip_status(tr("Offline"))
        .into_any_element()
}

/// Whether a cloud machine's state needs the person: failed, offline with a Retry, or reconnecting.
fn troubled(view: &crate::machine_view::StatusView) -> bool {
    view.tone == Tone::Warn || view.action == Some(Action::Retry) || view.label == "Reconnecting…"
}

/// A cloud session's title as Gateway keeps it, else its machine's name.
pub(super) fn cloud_title(machine: &CloudView) -> String {
    machine
        .info
        .title
        .clone()
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| machine.label(crate::machines::Room::Compact))
}

/// A cloud project: the cloud sessions on one repository that has no project here.
struct CloudProject {
    /// The repository's key (`repo_groups::repo_key`); empty for sessions with no known repository.
    key: String,
    name: String,
    sessions: Vec<CodeSession>,
}

/// Groups cloud sessions by their repository, in the order given; the ones with no known repository go last, as
/// "Cloud".
fn cloud_projects(sessions: impl IntoIterator<Item = (Option<String>, CodeSession)>) -> Vec<CloudProject> {
    let mut projects: Vec<CloudProject> = Vec::new();
    for (repo, session) in sessions {
        let key = repo
            .as_ref()
            .and_then(|repo| super::repo_groups::repo_key(std::slice::from_ref(repo)))
            .unwrap_or_default();
        match projects.iter_mut().find(|project| project.key == key) {
            Some(project) => project.sessions.push(session),
            None => projects.push(CloudProject {
                name: repo_name(repo.as_deref()),
                key,
                sessions: vec![session],
            }),
        }
    }
    projects.sort_by_key(|project| project.key.is_empty());
    projects
}

/// A repository's short name, in lower case ("nexus" for `github.com/acme/nexus`); "Cloud" with none.
fn repo_name(repo: Option<&str>) -> String {
    repo.and_then(crate::links::repo_ref)
        .and_then(|repo| repo.path.rsplit('/').next().map(str::to_string))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Cloud".into())
}

/// A small text action in a group's head ("Retry").
fn side_link(id: SharedString, label: SharedString, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(4.))
        .rounded(px(4.))
        .text_xs()
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground).bg(palette.hover))
        .child(label)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "cloud_row_menu_tests.rs"]
mod cloud_row_menu_tests;

#[cfg(test)]
#[path = "cloud_row_place_tests.rs"]
mod cloud_row_place_tests;

#[cfg(test)]
#[path = "cloud_row_send_tests.rs"]
mod cloud_row_send_tests;

#[cfg(test)]
#[path = "cloud_gateway_id_tests.rs"]
mod cloud_gateway_id_tests;

#[cfg(test)]
mod tests {
    use super::repo_name;

    #[test]
    fn a_cloud_project_is_named_for_its_repository() {
        // `repo_ref` keys a repository in lower case, as the projects are matched.
        assert_eq!(repo_name(Some("https://github.com/acme/Web-App")), "web-app");
        assert_eq!(repo_name(Some("git@github.com:acme/nexus.git")), "nexus");
        assert_eq!(repo_name(None), "Cloud");
    }
}
