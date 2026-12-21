//! The sidebar's one grouping: Projects, then Recent. A project is a Code project (a folder or a
//! repository) or a plain one, a name with no folder. A chat sits in one project or in Recent, never in two places
//! (`workspace/project_groups.rs` keeps where). This file draws the plain projects, the Projects head's "+" menu, the name field
//! for a new project and the chat menu's "Move to" list.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::code_dock::menu_box;
use super::gateway_groups::{GATEWAY_KEY, gateway_id};
use super::gateway_project_delete as delete;
use super::new_project::{DialogEvent, NewProjectDialog};
use super::project_import_run::{ImportEvent, ImportSheet};
use super::project_import_view::{
    OnClick, gap_line, local_head, local_head_menu, local_offer_foot, local_projects_more, offer_card,
};
use super::sidebar::Sidebar;
use super::sidebar::{ROW, ROW_TEXT, hint, note, small_button};
use super::{SettingsSection, View, Workspace, glyph};
use crate::code;
use crate::code::CodeProject;
use crate::i18n::tr;
use crate::model::SessionSummary;
use crate::models::project_import::Inputs;
use crate::models::projects_mode::ProjectsEvent;
use crate::palette::Palette;
use crate::project_groups::{self, Groups, Home};
use crate::ui::tooltip::Tip as _;
use crate::workspace::MenuTrigger as _;
use crate::workspace::menu_item_hover;

/// A plain project's menu row that removes it. Its chats go to Recent. `locales/app.yml` holds
/// its translations: the scan for untranslated `tr` texts reads literals, not this constant.
pub(super) const REMOVE_PLAIN: &str = "Remove project";

/// The groups of the organization on screen, and the sidebar's state around them.
pub(super) struct GroupsState {
    /// The organization these groups are for; None until an account arrives.
    org: Option<String>,
    pub groups: Groups,
    /// Where the next new chat goes: set by a plain project's "+".
    pub pending: Option<Home>,
    /// The section the next Code session goes in: set by a section's "+" while New session is open, and dropped when
    /// New session opens again or the person leaves it (`sidebar_sections.rs`).
    pub section_pending: Option<String>,
    /// Code sessions started from a section's "+", by their draft's id, with their section: each goes in it once it is
    /// made, however long that takes (`sidebar_sections.rs`).
    pub section_starts: std::collections::HashMap<String, SectionStart>,
    /// The sections' list in the section chip's menu and the session menu's Move to section page, which scrolls once
    /// it is long (`section_pick.rs`). One menu shows at a time, so they share it.
    pub section_scroll: ScrollHandle,
    /// The name field for a new plain project, while it is open.
    pub adding: Option<(Entity<InputState>, Subscription)>,
    /// The name field is in the new session's project menu: Enter makes the project and starts a chat in it.
    pub adding_in_menu: bool,
    /// The New project dialog, while open (`new_project.rs`).
    pub new_project: Option<(Entity<NewProjectDialog>, Subscription)>,
    /// An agent's `project.create`, while New project makes it (`agent_project_create.rs`).
    pub agent_create: Option<super::agent_project_create::AgentCreate>,
    /// The Import local projects sheet, while open (`project_import_run.rs`).
    pub import_sheet: Option<(Entity<ImportSheet>, Subscription)>,
    /// A Gateway project's set-up dialog, while open (`project_clone_here.rs`).
    pub clone_here: Option<super::project_clone_here::CloneHere>,
    /// The Gateway project the next project added here goes in: the folder the set-up dialog made.
    pub link_next_added: Option<String>,
    /// The Gateway project delete being asked about, while its dialog is open (`gateway_project_delete.rs`).
    pub gateway_delete: Option<super::gateway_project_delete::AskDelete>,
    /// The organization's groups didn't read, so they show empty. No save runs until a read succeeds: a save would
    /// write the empty groups over the organization's projects once the file reads again.
    unread: bool,
    /// A change isn't written yet: it came before the organization's groups were read, or its save failed
    /// (`save_with`).
    pub(super) unsaved: bool,
    /// The picks made before the first read, with the organization whose projects were drawn then: they join that
    /// organization's groups once a read of them succeeds, and no other organization's (`take_load`).
    early: Option<(String, Groups)>,
}

/// A Code session started for a section, until its runner says what it made. The store can list the session before
/// that: it goes in the section as soon as it shows, so it never shows in its project first.
pub(super) struct SectionStart {
    pub section: String,
    /// The project it starts in; None for a cloud start, whose project the cloud picks.
    pub project: Option<String>,
    /// The sessions listed when it started: none of them is the one it makes.
    pub known: std::collections::HashSet<String>,
    /// When it started (ms): a session older than that is not the one it makes.
    pub since: i64,
    /// The session taken for it once the store listed it, before the runner said.
    pub claimed: Option<String>,
}

/// Before an organization's groups read, they hold the default section alone, so the sessions with no folder have
/// somewhere to show (`project_groups::DEFAULT_SECTION`).
impl Default for GroupsState {
    fn default() -> Self {
        let mut state = GroupsState {
            org: None,
            groups: Groups::default(),
            pending: None,
            section_pending: None,
            section_starts: Default::default(),
            section_scroll: ScrollHandle::new(),
            adding: None,
            adding_in_menu: false,
            new_project: None,
            agent_create: None,
            import_sheet: None,
            clone_here: None,
            link_next_added: None,
            gateway_delete: None,
            unread: false,
            unsaved: false,
            early: None,
        };
        state.ensure_default_section();
        state
    }
}

/// Writes the organization's groups to the file (`project_groups::save`). A test can make the next write fail
/// (`FAIL_NEXT_SAVE`).
pub(super) fn save_file(org: &str, groups: &Groups) -> Result<Groups, String> {
    #[cfg(test)]
    if FAIL_NEXT_SAVE.with(|fail| fail.replace(false)) {
        return Err("refused by the test".into());
    }
    project_groups::save(org, groups)
}

#[cfg(test)]
thread_local! {
    /// The next `save_file` on this thread fails, once.
    pub(super) static FAIL_NEXT_SAVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl GroupsState {
    /// Whether the organization's groups are read: before the account read, a change has nowhere to save.
    pub(super) fn loaded(&self) -> bool {
        self.org.is_some()
    }

    /// Reads the organization's groups again with `load`, before a change from outside this window (an agent's), so it
    /// starts from what another window saved since. A project pick here whose save failed stays, and saves with the next
    /// change (`Groups::keep_picks`); any other such change goes. Answers a notice when the file doesn't read; the groups
    /// stay as they were.
    pub(super) fn reread(&mut self, load: impl FnOnce(&str) -> Result<Groups, String>) -> Option<String> {
        let org = self.org.clone()?;
        match load(&org) {
            Ok(mut groups) => {
                // The picks made before a first read that failed are this organization's: they join too.
                if let Some(early) = self.take_early(&org) {
                    groups.keep_picks(&early);
                    self.unsaved = true;
                }
                groups.keep_picks(&self.groups);
                self.groups = groups;
                self.unread = false;
                self.ensure_default_section();
                None
            }
            Err(error) => Some(tr("Couldn't read your projects: {error}").replace("{error}", &error)),
        }
    }

    /// Takes the organization's groups as read (`project_groups::load`). Answers the notice for a failed read.
    ///
    /// Signed in again, the window draws the Gateway projects of the account it was last in before this read arrives
    /// (`ProjectsMode::signed_in`), so the person can already put a folder in a project or close the offer. Those
    /// picks (`Groups::keep_picks`) join the groups read when `drawn`, the organization drawn then, is `org`, and stay
    /// `unsaved` for the caller to save. A read that fails, or a read of another organization, keeps them for the next
    /// read of the drawn organization that works.
    fn take_load(&mut self, org: &str, read: Result<Groups, String>, drawn: Option<&str>) -> Option<String> {
        let first = self.org.is_none();
        // A read of the same organization after one failed: the project picks made over the empty groups since stay.
        let since_failed_read = (self.unread && self.org.as_deref() == Some(org)).then(|| self.groups.clone());
        if first && self.unsaved {
            match drawn {
                Some(drawn) => self.early = Some((drawn.to_string(), std::mem::take(&mut self.groups))),
                None => log::info!("project picks made before the account read name no organization: not saved"),
            }
        }
        self.unsaved = false;
        self.org = Some(org.to_string());
        self.pending = None;
        self.section_pending = None;
        self.section_starts.clear();
        let notice = match read {
            Ok(mut groups) => {
                if let Some(early) = self.take_early(org) {
                    groups.keep_picks(&early);
                    self.unsaved = true;
                } else if self.early.is_some() {
                    log::info!("project picks made before the account read are another organization's: they wait");
                }
                if let Some(since) = since_failed_read.filter(Groups::has_changed_picks) {
                    groups.keep_picks(&since);
                    self.unsaved = true;
                }
                self.groups = groups;
                self.unread = false;
                None
            }
            Err(error) => {
                if self.early.is_some() {
                    log::warn!("project groups didn't read: the picks made before stay until a read works");
                }
                // Another failed read: the project picks made since the last one still wait for a read that works.
                let mut empty = Groups::default();
                if let Some(since) = since_failed_read.filter(Groups::has_changed_picks) {
                    empty.keep_picks(&since);
                }
                self.groups = empty;
                self.unread = true;
                Some(tr("Couldn't read your projects: {error}").replace("{error}", &error.to_string()))
            }
        };
        self.ensure_default_section();
        notice
    }

    /// The picks made before the first read, when they are `org`'s. Another organization's stay until a read of
    /// theirs works.
    fn take_early(&mut self, org: &str) -> Option<Groups> {
        if self.early.as_ref().is_some_and(|(drawn, _)| drawn == org) {
            self.early.take().map(|(_, early)| early)
        } else {
            None
        }
    }

    /// The sessions with no folder go to the default section, so every organization's groups have one
    /// (`project_groups::DEFAULT_SECTION`). It is saved with the next change.
    pub(super) fn ensure_default_section(&mut self) {
        self.groups.ensure_default_section(&tr("General"));
    }

    /// Saves the groups with `save`. After a failed read it reads again with `load` first: a read that works now takes
    /// the file's groups, and the change made over the empty ones is dropped, except project picks, which save then
    /// with the picks made before the first read (`Groups::keep_picks`). Before the groups
    /// are read at all there is no file to write yet: the change waits (`unsaved`), and the account read keeps its
    /// Gateway picks and saves them (`take_load`). Answers a notice.
    pub(super) fn save_with(
        &mut self,
        load: impl FnOnce(&str) -> Result<Groups, String>,
        save: impl FnOnce(&str, &Groups) -> Result<Groups, String>,
    ) -> Option<String> {
        let Some(org) = self.org.clone() else {
            log::info!("project groups changed before their organization was read: saved once it is");
            self.unsaved = true;
            return None;
        };
        if self.unread {
            return match load(&org) {
                Ok(mut groups) => {
                    // The picks made before the first read, which failed, and those made since, are saved now.
                    let early = self.take_early(&org);
                    if let Some(early) = &early {
                        groups.keep_picks(early);
                    }
                    let picked_since = self.groups.has_changed_picks();
                    groups.keep_picks(&self.groups);
                    self.groups = groups;
                    self.unread = false;
                    self.ensure_default_section();
                    let mut pick_saved = false;
                    // An early closed offer saves too, though it changed no folder.
                    if early.is_some() || self.groups.has_changed_picks() {
                        match save(&org, &self.groups) {
                            Ok(saved) => {
                                self.groups = saved;
                                pick_saved = picked_since;
                            }
                            Err(_) => {
                                log::warn!("project groups: the project picks made while they didn't read didn't save");
                                self.unsaved = true;
                            }
                        }
                    }
                    // A project pick made over the empty groups saved: nothing to make again.
                    (!pick_saved).then(|| {
                        tr("Your projects loaded just now, so that change wasn't saved. Make it again.").to_string()
                    })
                }
                Err(error) => {
                    Some(tr("Couldn't save your projects, as they didn't read: {error}").replace("{error}", &error))
                }
            };
        }
        // The groups as saved: the picks another window saved since this one read them come along.
        match save(&org, &self.groups) {
            Ok(saved) => {
                self.groups = saved;
                self.unsaved = false;
                None
            }
            Err(error) => {
                self.unsaved = true;
                Some(tr("Couldn't save your projects: {error}").replace("{error}", &error))
            }
        }
    }
}

impl Workspace {
    /// Reads the organization's groups when the organization on screen changed, or when its last read failed.
    /// `drawn` is the organization whose projects showed before this read (`ProjectsMode::scope`): picks made then
    /// are its own.
    pub(super) fn load_groups(&mut self, org: &str, drawn: Option<&str>) {
        if self.groups.org.as_deref() == Some(org) && !self.groups.unread {
            return;
        }
        if let Some(notice) = self.groups.take_load(org, project_groups::load(org), drawn) {
            self.notice = Some(notice.into());
        }
        // A pick made before this read: its first save.
        if self.groups.unsaved {
            self.save_groups();
        }
    }

    /// Reads the organization's groups again, after a handle rename moved them (`org_rename.rs`).
    pub(super) fn reload_groups(&mut self, org: &str) {
        self.groups.org = None;
        self.load_groups(org, None);
    }

    pub(super) fn save_groups(&mut self) {
        if let Some(notice) = self.groups.save_with(project_groups::load, save_file) {
            self.notice = Some(notice.into());
        }
    }

    /// Pin or unpin Gateway project `id` on this computer (`gateway_groups.rs`).
    pub(super) fn pin_gateway_project(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        self.overlay.close_project_menu();
        self.org_scope.projects_mode.update(cx, |mode, _| mode.clear_errors());
        self.groups.groups.set_gateway_pin(id, pinned);
        self.save_groups();
        cx.notify();
    }

    /// Hide Gateway project `id` on this computer: it waits under "Archived", and its folders' sessions show under "On
    /// this computer" meanwhile. Show brings it back.
    pub(super) fn hide_gateway_project(&mut self, id: &str, hidden: bool, cx: &mut Context<Self>) {
        self.overlay.close_project_menu();
        self.org_scope.projects_mode.update(cx, |mode, _| mode.clear_errors());
        self.groups.groups.set_gateway_hidden(id, hidden);
        self.save_groups();
        cx.notify();
    }

    /// A Gateway project's menu (`gateway_rows::project_actions`), with its rows' listeners.
    /// `ids` are its folders, one per computer that has it: the trust row reads and writes them.
    pub(super) fn render_gateway_menu(
        &self,
        lead: &code::CodeProject,
        ids: &[String],
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = super::gateway_groups::gateway_id(&lead.id)
            .unwrap_or_default()
            .to_string();
        let (pin_id, pinned) = (id.clone(), lead.pinned);
        let (rename_lead, name) = (lead.id.clone(), lead.name.clone());
        let delete_id = id.clone();
        let can_delete = self.org_scope.projects_mode.read(cx).can_delete(&id);
        let actions = super::gateway_rows::MenuActions {
            new_section: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| this.new_section(None, window, cx))),
            pin: Box::new(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.pin_gateway_project(&pin_id, !pinned, cx)),
            ),
            hide: Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| this.hide_gateway_project(&id, true, cx))),
            rename: Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.begin_project_rename(&rename_lead, &name, window, cx)
            })),
            delete: Box::new(
                cx.listener(move |this, _: &ClickEvent, _, cx| delete::GatewayDelete::ask(this, &delete_id, cx)),
            ),
            can_delete,
            close: Box::new(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.overlay.close_project_menu();
                cx.notify();
            })),
        };
        let offline = self.projects_offline(cx);
        let trust = self.render_project_trust(&lead.id, ids, palette, window, cx);
        let cloud = super::projects_mode::cloud_parts(self.project_link(&lead.id, cx), palette);
        super::gateway_rows::project_actions(lead, offline, trust, cloud, actions, palette)
    }

    /// Edit Gateway project `lead`'s name in its row (`gateway_rows::name`): Enter saves it, a click away or Escape keeps
    /// the old one.
    pub(super) fn begin_project_rename(&mut self, lead: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project_rename(lead, name, None, window, cx);
    }

    /// Edit Code project `lead`'s name in its row, as a Gateway project's: Enter renames it and its copies (`members`)
    /// in this computer's list, a click away or Escape keeps the old one. Its folder keeps its own name.
    pub(super) fn begin_code_project_rename(
        &mut self,
        lead: &str,
        members: Vec<String>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project_rename(lead, name, Some(members), window, cx);
    }

    /// The name field in project `lead`'s row. `members` are a Code project's copies, renamed through their runners;
    /// None is a Gateway project, renamed on the Gateway.
    fn open_project_rename(
        &mut self,
        lead: &str,
        name: &str,
        members: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay.close_project_menu();
        self.org_scope.projects_mode.update(cx, |mode, _| mode.clear_errors());
        if members.is_none() && self.projects_offline(cx) {
            return;
        }
        let old = name.to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name.to_string(), window, cx);
            state
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, state, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let name = state.read(cx).value().to_string();
                    let Some(renaming) = this.org_scope.project_ui.renaming.take() else {
                        return;
                    };
                    match &members {
                        None => {
                            if let Some(id) = super::gateway_groups::gateway_id(&renaming.id) {
                                this.rename_gateway_project(id, name, cx);
                            }
                        }
                        Some(members) => {
                            let name = name.trim();
                            // Blank or unchanged keeps the name, as a click away does.
                            if !name.is_empty() && name != old {
                                this.rename_code_project(members, name, cx);
                            }
                        }
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.org_scope.project_ui.renaming = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |state, cx| state.focus(window, cx));
        self.org_scope.project_ui.renaming = Some(super::gateway_rows::ProjectRenaming {
            id: lead.to_string(),
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The chat's project, when the project is still there. A chat in an archived or removed Code project is in Recent.
    pub(super) fn chat_project(&self, chat: &str) -> Option<Home> {
        match self.groups.groups.home_of(chat)? {
            Home::Code(id) if !self.projects.iter().any(|project| project.id == id) => None,
            home => Some(home),
        }
    }

    /// The chats filed in `home`, newest first.
    pub(super) fn chats_in<'a>(&'a self, home: &Home, chats: &'a [SessionSummary]) -> Vec<&'a SessionSummary> {
        chats
            .iter()
            .filter(|session| self.chat_project(&session.id).as_ref() == Some(home))
            .collect()
    }

    /// Files a chat, or sends it back to Recent with None, and closes the row's menu.
    pub(super) fn file_chat(&mut self, chat: String, home: Option<Home>, cx: &mut Context<Self>) {
        self.groups.groups.file(&chat, home);
        self.overlay.close_row_menu();
        self.save_groups();
        cx.notify();
    }

    /// A chat Gateway just made: it goes where the "+" that started it pointed.
    pub(super) fn file_new_chat(&mut self, chat: &str) {
        if let Some(home) = self.groups.pending.take() {
            self.groups.groups.file(chat, Some(home));
            self.save_groups();
        }
    }

    /// A new chat that lands in a plain project.
    pub(super) fn new_chat_in(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::NewCode) {
            self.new_plain_session(window, cx);
        }
        self.code_form.plain = true;
        self.groups.pending = Some(Home::Plain(id));
    }

    /// Opens the name field for a new plain project: in the new session's project menu (`in_menu`), where Enter also
    /// starts a chat in it. The sidebar's New project is the dialog (`new_project.rs`).
    pub(super) fn begin_new_project(&mut self, in_menu: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.account_gateway().is_none() {
            return;
        }
        self.overlay.close_add_group_menu();
        self.groups.adding_in_menu = in_menu;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Project name")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let name = state.read(cx).value().to_string();
                    this.groups.adding = None;
                    if let Some(id) = this.groups.groups.add(&name, code::now_ms()) {
                        this.save_groups();
                        this.sidebar.edit(cx, |sidebar, cx| sidebar.reveal(&id, cx));
                        if this.groups.adding_in_menu {
                            this.overlay.close_launch_menu();
                            this.new_chat_in(id, window, cx);
                        }
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.groups.adding = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |state, cx| state.focus(window, cx));
        self.groups.adding = Some((input, subscription));
        cx.notify();
    }

    /// The project menu's "New project “name”": a plain project by that name, and a chat in it. A name already taken
    /// picks that project.
    pub(super) fn add_project_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.groups.groups.add(name, code::now_ms()) {
            self.save_groups();
            self.sidebar.edit(cx, |sidebar, cx| sidebar.reveal(&id, cx));
            self.overlay.close_launch_menu();
            self.new_chat_in(id, window, cx);
        }
        cx.notify();
    }

    fn remove_plain_project(&mut self, id: String, cx: &mut Context<Self>) {
        self.groups.groups.remove(&id);
        self.save_groups();
        cx.notify();
    }

    /// The Projects head's "+": New project and Open a folder. A repository needs no adding: a new session picks it
    /// (the project menu's From GitHub), and its project shows with the session.
    pub(super) fn render_add_project(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.overlay.add_group_menu();
        let button = small_button("projects-add", Lucide::Plus, palette)
            .size(px(28.))
            .when(open, |button| button.bg(palette.selected))
            // No tooltip over its own open menu.
            .map(|button| {
                if open {
                    button.aria_label(tr("Add a project"))
                } else {
                    button.tip_icon(tr("Add a project"))
                }
            })
            .menu_trigger(
                open,
                cx,
                |this| this.overlay.add_group_menu(),
                |this, _, cx| {
                    this.toggle_overlay(Overlay::AddGroupMenu);
                    cx.notify();
                },
            );
        let item = |id: &'static str, icon: Lucide, label: SharedString, detail: SharedString| {
            h_flex()
                .id(id)
                .min_h(px(44.))
                .px(px(8.))
                .gap(px(10.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(glyph(icon, palette.icon).size(px(16.)))
                .child(
                    v_flex()
                        .min_w(px(0.))
                        .child(div().text_color(palette.foreground).child(label))
                        .child(div().text_xs().text_color(palette.faint).child(detail)),
                )
        };
        div().relative().child(button).when(open, |anchor| {
            anchor.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(0.), px(30.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            menu_box("projects-add-menu", 260., palette)
                                .text_size(px(ROW_TEXT))
                                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.overlay.close_add_group_menu();
                                    cx.notify();
                                }))
                                .children(self.account_gateway().is_some().then(|| {
                                    // The New project dialog, in both modes; off while Gateway mode is offline. Local
                                    // mode is never offline here: its dialog still makes a project on this computer.
                                    let detail = format!("Repos and people, in {}", self.org_shown(cx));
                                    let row = item("project-new", Lucide::FolderPlus, tr("New project"), detail.into());
                                    if self.projects_offline(cx) {
                                        return v_flex()
                                            .child(row.opacity(0.4).cursor_default())
                                            .child(
                                                super::new_project_view::line(
                                                    "project-new-offline",
                                                    Lucide::Info,
                                                    palette.icon,
                                                    "You're offline. New projects wait until Nexus reconnects.",
                                                    palette,
                                                )
                                                .debug_selector(|| "project-new-offline".into())
                                                .px(px(8.))
                                                .pb(px(4.)),
                                            )
                                            .into_any_element();
                                    }
                                    row.on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_new_project(window, cx);
                                    }))
                                    .into_any_element()
                                }))
                                .child(
                                    item(
                                        "project-folder",
                                        Lucide::FolderOpen,
                                        tr("Open a folder"),
                                        tr("A folder on this computer"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.overlay.close_add_group_menu();
                                        this.add_project(cx);
                                    })),
                                ),
                        ),
                )
                .with_priority(1),
            )
        })
    }

    /// The "+" menu's and the palette's New project: the dialog (`new_project.rs`), in both modes. Its lists are reads
    /// only; in Local mode nothing writes to `/v1/projects`.
    pub(super) fn open_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_add_group_menu();
        let seen = self.cloud_ui.repos.clone();
        let (who, mode, gateway) = (
            self.project_who(cx),
            self.org_scope.projects_mode.clone(),
            self.projects_gateway(),
        );
        let dialog = cx.new(|cx| {
            let mut dialog = NewProjectDialog::new(who, seen, mode, gateway, window, cx);
            dialog.github_waiting = self.cloud_ui.github_wait.is_some();
            dialog
        });
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event: &DialogEvent, window, cx| {
            match event {
                DialogEvent::Closed => this.groups.new_project = None,
                DialogEvent::ConnectGithub => this.open_github_connection(window, cx),
                DialogEvent::MakeHere(folder) => this.make_project_here(dialog, folder, window, cx),
                DialogEvent::OpenProject(id) => {
                    this.groups.new_project = None;
                    this.open_made_project(id, cx);
                }
                DialogEvent::OpenSettings { page, closed } => {
                    if *closed {
                        this.groups.new_project = None;
                    }
                    this.open_settings(SettingsSection::Page(*page), window, cx);
                }
            }
            // An agent's create follows the dialog: closed, or its folder added (`agent_project_create.rs`).
            this.agent_create_step(window, cx);
            cx.notify();
        });
        self.groups.new_project = Some((dialog, subscription));
        if super::new_project::read_github_again(&self.cloud_ui.repos) {
            self.load_cloud_repos(window, cx);
        }
        cx.notify();
    }

    /// An agent's `project.create` (`agent_project_create.rs`): New project opens, filled in for it, and `reply` gets
    /// the answer once the project is made.
    pub(crate) fn agent_create_project(
        &mut self,
        name: String,
        repos: Vec<String>,
        personal: bool,
        reply: super::AgentReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.org_scope.projects_mode.clone();
        if let Some(error) = super::agent_project_create::refusal(
            self.groups.new_project.is_some() || self.groups.agent_create.is_some(),
            mode.read(cx).mode().gateway() && self.projects_offline(cx),
            !repos.is_empty() && self.projects_gateway().is_none(),
        ) {
            return reply(Err(error));
        }
        self.open_new_project(window, cx);
        let Some(dialog) = self.groups.new_project.as_ref().map(|(dialog, _)| dialog.clone()) else {
            return reply(Err(nexus_workbench::linked::OrchError::new(
                nexus_workbench::linked::OrchCode::Failed,
                "The Nexus window could not open New project.",
            )));
        };
        let subscriptions = vec![
            cx.observe_in(&dialog, window, |this, _, window, cx| {
                this.agent_create_step(window, cx)
            }),
            cx.observe_in(&mode, window, |this, _, window, cx| this.agent_create_step(window, cx)),
            cx.subscribe(&mode, |this, _, event: &ProjectsEvent, cx| {
                if let ProjectsEvent::Made(id) = event
                    && let Some(answer) = this.groups.agent_create.as_ref().and_then(|create| create.made(id))
                    && let Some(create) = this.groups.agent_create.take()
                {
                    create.answer(answer);
                    cx.notify();
                }
            }),
        ];
        let create = super::agent_project_create::AgentCreate::new(
            &dialog,
            name,
            repos,
            personal,
            reply,
            subscriptions,
            window,
            cx,
        );
        self.groups.agent_create = Some(create);
        self.agent_create_step(window, cx);
    }

    /// Move an agent's create on (`AgentCreate::step`), and answer it once it is over.
    pub(super) fn agent_create_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.groups.new_project.is_some();
        let Some(answer) = self
            .groups
            .agent_create
            .as_mut()
            .and_then(|create| create.step(open, window, cx))
        else {
            return;
        };
        if let Some(create) = self.groups.agent_create.take() {
            create.answer(answer);
        }
        cx.notify();
    }

    /// Local mode's "Make it on this computer" (`DialogEvent::MakeHere`): a Code project in `folder`, as Open a folder
    /// makes one. The folder is made if it is new; the project is added (`CodeRunner::add_project`), and its added event
    /// opens a new session in it with the full home. A folder that can't be made keeps the dialog open and says why.
    fn make_project_here(
        &mut self,
        dialog: &Entity<NewProjectDialog>,
        folder: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.account_gateway().is_none() {
            return;
        }
        let refused = if !self.project_scope_ready(cx) {
            Some("Wait for the workspace to open, then try again.".into())
        } else if self.runner.is_none() {
            Some(self.read_only_note())
        } else {
            std::fs::create_dir_all(folder)
                .err()
                .map(|error| format!("The folder could not be made: {error}").into())
        };
        if let Some(why) = refused {
            dialog.update(cx, |dialog, cx| dialog.folder_refused(why, cx));
            return;
        }
        if let Some(runner) = &self.runner {
            runner.add_project(folder.to_path_buf(), Some(cx.entity_id()));
        }
        dialog.update(cx, |dialog, cx| dialog.made_here(window, cx));
        self.groups.new_project = None;
    }

    /// Show a made project: its group unfolds, is the one picked, and the list scrolls to it (sidebar crate, `reveal.rs`).
    pub(super) fn open_made_project(&mut self, id: &str, cx: &mut Context<Self>) {
        let lead = format!("{GATEWAY_KEY}{id}");
        self.org_scope
            .projects_mode
            .update(cx, |mode, _| mode.set_made(Some(lead.clone())));
        self.sidebar
            .edit(cx, |sidebar, cx| sidebar.fold_project(&lead, false, cx));
        self.sidebar.edit(cx, |sidebar, cx| sidebar.reveal(&lead, cx));
    }

    /// What Import's plan reads now (`GatewayGroups::import_inputs`); `paths` reads each folder's path, which the
    /// offer, counting while it draws, leaves out.
    fn import_inputs(&self, paths: bool, cx: &App) -> Inputs {
        let code = self.code.as_ref().filter(|_| paths);
        let path = |local: &str| {
            code.and_then(|code| code.project_folder(local).ok())
                .map(|path| crate::pages::desktop_app::tilde(&path.to_string_lossy()))
        };
        // Local mode has no Gateway list: no project holds a repository, and no folder is in a group.
        if !self.org_scope.projects_mode.read(cx).mode().gateway() {
            return Inputs::local(&self.projects, &self.groups.groups.projects, self.org_shown(cx), &path);
        }
        self.gateway_view(cx)
            .map(|view| view.import_inputs(self.org_shown(cx), &path))
            .unwrap_or_default()
    }

    /// Open Import's sheet (`project_import_run.rs`), in both modes; Local mode's has Import off.
    pub(super) fn open_import_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_local_head_menu();
        let Some(scope) = self.org_scope.projects_mode.read(cx).scope().map(str::to_string) else {
            return;
        };
        let inputs = self.import_inputs(true, cx);
        let (personal_org, mode, gateway) = (
            self.personal_org(cx),
            self.org_scope.projects_mode.clone(),
            self.projects_gateway(),
        );
        let sheet = cx.new(|cx| ImportSheet::new(scope.clone(), inputs, personal_org, mode, gateway, window, cx));
        let subscription = cx.subscribe(&sheet, move |this, _, event: &ImportEvent, cx| {
            match event {
                ImportEvent::Closed => this.groups.import_sheet = None,
                // The offer has done its job for this account.
                ImportEvent::Started => {
                    this.groups.groups.dismiss_import(&scope);
                    this.save_groups();
                }
                ImportEvent::Linked { local, project } => {
                    this.groups.groups.set_gateway_link(local, project);
                    this.save_groups();
                }
                ImportEvent::Finished => {
                    this.link_project_folders(cx);
                    this.projects_refresh(cx);
                }
            }
            cx.notify();
        });
        self.groups.import_sheet = Some((sheet, subscription));
        cx.notify();
    }

    /// How many projects here the one-time offer says can join: online, not dismissed for this account and mode
    /// (`ProjectsMode::offer_scope`), and the linked repositories read (once per account). None: no offer.
    fn import_offer(&self, cx: &App) -> Option<usize> {
        let mode = self.org_scope.projects_mode.read(cx);
        let scope = mode.offer_scope()?;
        if mode.offline() || self.groups.import_sheet.is_some() || self.groups.groups.import_dismissed(&scope) {
            return None;
        }
        let linked = mode.linked_for_offer().flatten()?;
        let movable = self.import_inputs(false, cx).plan(linked).movable();
        (movable > 0).then_some(movable)
    }

    /// Not now: the offer goes for this organization, account and mode. The ⋯ by "On this computer" (by Projects in
    /// Local mode) still opens the sheet.
    pub(super) fn dismiss_import_offer(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.org_scope.projects_mode.read(cx).offer_scope() else {
            return;
        };
        self.groups.groups.dismiss_import(&scope);
        self.save_groups();
        self.org_scope
            .projects_mode
            .update(cx, |mode, cx| mode.show_import_hint(cx));
        cx.notify();
    }

    /// Gateway mode's "On this computer" head, with its ⋯ (Import), the line after Not now, and the offer once.
    pub(super) fn render_local_head(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let menu = self.render_import_menu(palette, cx);
        let offer = self.render_offer_card(palette, cx);
        let hint = self.org_scope.projects_mode.read(cx).import_hint();
        local_head(menu, self.on_import_more(cx), hint, offer, palette)
    }

    /// Local mode (design `pag_efI7bKnKBTc3`, L-MENU): the Projects head's ⋯, left of its +, with Gateway mode's menu.
    /// None in Gateway mode, which has the "On this computer" head instead.
    pub(super) fn render_local_projects_more(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.org_scope.projects_mode.read(cx).mode().gateway() || self.account_gateway().is_none() {
            return None;
        }
        let menu = self.render_import_menu(palette, cx);
        Some(local_projects_more(menu, self.on_import_more(cx), palette))
    }

    /// Local mode (L-OFFER): the offer and the line after Not now, at the foot of Projects, so no row moves.
    pub(super) fn render_local_offer_foot(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.org_scope.projects_mode.read(cx);
        if mode.mode().gateway() {
            return None;
        }
        let hint = mode.import_hint();
        let offer = self.render_offer_card(palette, cx);
        local_offer_foot(hint, offer, palette)
    }

    /// The ⋯ menu of Import, while open: Import into the organization, off while offline.
    fn render_import_menu(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let org = self.org_shown(cx);
        let offline = self.projects_offline(cx);
        self.overlay.local_head_menu().then(|| {
            let on_import = (!offline).then(|| -> OnClick {
                Box::new(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_import_sheet(window, cx);
                }))
            });
            let on_away = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.overlay.close_local_head_menu();
                cx.notify();
            });
            local_head_menu(&org, on_import, on_away, palette)
        })
    }

    /// The ⋯ that opens Import's menu.
    fn on_import_more(&self, cx: &mut Context<Self>) -> OnClick {
        Box::new(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_overlay(Overlay::LocalHeadMenu);
            cx.notify();
        }))
    }

    /// The one-time offer card, while it shows (`import_offer`).
    fn render_offer_card(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let org = self.org_shown(cx);
        self.import_offer(cx).map(|count| {
            let on_review = Box::new(cx.listener(|this, _, window, cx| this.open_import_sheet(window, cx)));
            let on_dismiss = Box::new(cx.listener(|this, _, _, cx| this.dismiss_import_offer(cx)));
            offer_card(count, &org, on_review, on_dismiss, palette)
        })
    }

    /// A made project's line under its Gateway group (`gateway`): what did not save, and Retry.
    pub(super) fn render_gap_line(
        &self,
        lead: &CodeProject,
        gateway: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = gateway_id(&lead.id).filter(|_| gateway)?.to_string();
        let mode = self.org_scope.projects_mode.read(cx);
        let (text, running) = mode.gap_line(&id)?;
        let offline = mode.offline();
        let retry = id.clone();
        let on_retry = Box::new(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.retry_gap(&retry, cx);
        }));
        Some(gap_line(&id, text, running, offline, on_retry, palette))
    }

    /// Esc on New project's dialog: its picker or role menu, then the dialog. It takes the key before anything behind.
    pub(super) fn new_project_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((dialog, _)) = &self.groups.new_project else {
            return false;
        };
        if key.key != "escape" {
            return false;
        }
        dialog.clone().update(cx, |dialog, cx| dialog.escape(window, cx));
        cx.stop_propagation();
        true
    }

    /// Esc on Import's sheet closes it, unless it runs.
    pub(super) fn import_sheet_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((sheet, _)) = &self.groups.import_sheet else {
            return false;
        };
        if key.key != "escape" {
            return false;
        }
        sheet.clone().update(cx, |sheet, cx| sheet.close(window, cx));
        cx.stop_propagation();
        true
    }

    /// The name field for a new project, in the list where the project will appear.
    pub(super) fn render_new_project_field(&self, in_menu: bool, palette: Palette) -> Option<AnyElement> {
        let (input, _) = self
            .groups
            .adding
            .as_ref()
            .filter(|_| self.groups.adding_in_menu == in_menu)?;
        Some(
            h_flex()
                .h(px(ROW))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .bg(palette.selected)
                .text_size(px(ROW_TEXT))
                .child(glyph(Lucide::Folder, palette.icon))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(gpui_kit::component::input::Input::new(input).appearance(false)),
                )
                .into_any_element(),
        )
    }

    /// A plain project: its head (fold, "+" for a new chat in it, "…" to remove it) and its chats. `slot`, given
    /// outside a search, lets the person drag it to another place in the list (`project_drag.rs`).
    pub(super) fn render_plain_project(
        &self,
        sb: &Sidebar,
        project: &project_groups::PlainProject,
        slot: Option<super::project_drag::ProjectSlot>,
        now: i64,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let home = Home::Plain(project.id.clone());
        let chat_rows = self.chat_sessions.rows(cx);
        let chats = self.chats_in(&home, &chat_rows);
        let folded = sb.folded_plain_projects.contains(&project.id);
        // The head is a Code project's (`render_projects`): the cloud slot and the count at rest, and on hover "+" and
        // "⋯" slide in on the right while they make room. The "⋯" menu holds what a plain project can do: Remove.
        let menu_open = self.overlay.project_menu().map(String::as_str) == Some(project.id.as_str());
        let reveal = if menu_open {
            super::folder_motion::Transition::settled(1.)
        } else {
            sb.project_hover_motion.get(&project.id).copied().unwrap_or_default()
        };
        let action_width = 46.;
        let actions = h_flex()
            .w(px(action_width))
            .h(px(ROW))
            .flex_none()
            .items_center()
            .gap(px(2.))
            .child({
                let id = project.id.clone();
                let tip: SharedString = tr("New session in {project}")
                    .replace("{project}", &project.name)
                    .into();
                small_button(
                    SharedString::from(format!("plain-new-{}", project.id)),
                    Lucide::Plus,
                    palette,
                )
                .tip_icon(tip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.new_chat_in(id.clone(), window, cx);
                }))
            })
            .child({
                let id = project.id.clone();
                small_button(
                    SharedString::from(format!("plain-more-{}", project.id)),
                    Lucide::Ellipsis,
                    palette,
                )
                .menu_trigger(
                    menu_open,
                    cx,
                    {
                        let id = id.clone();
                        move |this| this.overlay.project_menu().map(String::as_str) == Some(id.as_str())
                    },
                    // A plain project has no folder, so no Claude trust to read for the menu.
                    move |this, _, cx| this.toggle_project_menu(&id, &[], cx),
                )
            });
        let id = project.id.clone();
        let head = h_flex()
            .id(SharedString::from(format!("plain-{}", project.id)))
            .debug_selector(|| format!("plain-{}", project.id))
            .on_hover({
                let id = project.id.clone();
                sb.on(move |sb, hovered: &bool, _, cx| {
                    sb.project_hover_motion
                        .entry(id.clone())
                        .or_default()
                        .retarget(if *hovered { 1. } else { 0. }, crate::motion::UI);
                    cx.notify();
                })
            })
            .relative()
            .h(px(ROW))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .text_size(px(ROW_TEXT))
            .text_color(palette.secondary)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .on_click(sb.on(move |sb, _, _, cx| {
                if !sb.folded_plain_projects.remove(&id) {
                    sb.folded_plain_projects.insert(id.clone());
                }
                sb.save_folds();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, {
                let id = project.id.clone();
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_overlay(Overlay::ProjectMenu(id.clone()));
                    cx.notify();
                })
            })
            // As a Code project's: a press where "+" is sliding in lands on this zone, not on the fold.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(8.))
                    .w(px(action_width))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            )
            // A project just made scrolls the list to its head (sidebar crate, `reveal.rs`).
            .children(sb.reveal.marker(|key| key == project.id, &sb.filter.scroll))
            .child(glyph(
                if folded { Lucide::Folder } else { Lucide::FolderOpen },
                palette.icon,
            ))
            .child(div().flex_1().min_w(px(0.)).truncate().child(project.name.clone()))
            // The cloud status chip (`projects_mode.rs`), nothing while projects are off, as on a Code project.
            .children(super::projects_mode::status_slot(
                self.project_link(&project.id, cx),
                palette,
            ))
            .when(!chats.is_empty(), |row| {
                let selector = format!("project-count-{}", project.id);
                row.child(
                    div()
                        .debug_selector(move || selector.clone())
                        .min_w(px(16.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .child(hint(chats.len().to_string(), palette)),
                )
            })
            .child({
                let frame = div().flex_none().overflow_hidden().child(actions);
                reveal.draw(frame, format!("plain-actions-{}", project.id), move |frame, value| {
                    // Closed, the actions take no width and cancel the row's gap, as on a Code project.
                    frame
                        .w(px(action_width * value))
                        .ml(px(-8. * (1. - value)))
                        .opacity(value)
                })
            })
            .when(menu_open, |head| {
                head.child(self.render_plain_project_menu(project, palette, cx))
            });
        let rows: Vec<AnyElement> = if folded {
            Vec::new()
        } else {
            chats
                .iter()
                .map(|chat| self.render_filed_chat(sb, chat, now, palette, cx))
                .collect()
        };
        let head = match &slot {
            Some(slot) => self.project_drag_source(head.into_any_element(), slot, &project.name, palette, cx),
            None => head.into_any_element(),
        };
        let block = v_flex()
            .child(head)
            .children(rows)
            .when(!folded && chats.is_empty(), |column| {
                column.child(div().pl(px(40.)).child(note(tr("No sessions yet"), palette.faint)))
            })
            .into_any_element();
        match slot {
            Some(slot) => self.project_drop_target(sb, block, slot, palette, cx),
            None => block,
        }
    }

    /// A plain project's "⋯" menu, as a Code project's (`REMOVE_PLAIN` its one row) (`render_project_actions`): Remove, whose chats go to Recent.
    fn render_plain_project_menu(
        &self,
        project: &project_groups::PlainProject,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = project.id.clone();
        // Named as a Code project's rows are ("Archive project").
        let remove = super::sidebar::menu_row("plain-project-remove", Lucide::Trash, tr(REMOVE_PLAIN), palette)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.overlay.close_project_menu();
                this.remove_plain_project(id.clone(), cx);
            }));
        div().absolute().right_0().top(px(ROW)).child(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(2.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        menu_box(
                            SharedString::from(format!("plain-project-menu-{}", project.id)),
                            200.,
                            palette,
                        )
                        .debug_selector({
                            let selector = format!("plain-project-menu-{}", project.id);
                            move || selector.clone()
                        })
                        .text_size(px(ROW_TEXT))
                        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.overlay.close_project_menu();
                            cx.notify();
                        }))
                        .child(remove),
                    ),
            )
            .with_priority(1),
        )
    }

    /// A chat inside a project: the chat's row, set in under the project's name as a Code session's row is.
    pub(super) fn render_filed_chat(
        &self,
        sb: &Sidebar,
        chat: &SessionSummary,
        now: i64,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .pl(px(super::sidebar::SESSION_INDENT - 8.))
            .child(self.render_chat_row(sb, chat, false, false, now, palette, cx))
            .into_any_element()
    }

    /// The chat menu's "Move to" list: Recent, the plain projects, then the Code projects. The chat's own place is
    /// checked and does nothing.
    pub(super) fn render_move_list(&self, chat: &str, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let here = self.chat_project(chat);
        let places = move_places(&self.groups.groups.projects, &self.projects);
        let rows = places.into_iter().enumerate().map(|(index, place)| {
            let current = place.holds(&here);
            let (home, name, icon) = (place.home, place.name, place.icon);
            let chat = chat.to_string();
            h_flex()
                .id(SharedString::from(format!("move-{index}")))
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(glyph(icon, palette.icon).size(px(16.)))
                .child(div().flex_1().min_w(px(0.)).truncate().child(name))
                .when(current, |row| {
                    row.child(glyph(Lucide::Check, palette.foreground).size(px(14.)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if current {
                        this.overlay.close_row_menu();
                        cx.notify();
                    } else {
                        this.file_chat(chat.clone(), home.clone(), cx);
                    }
                }))
        });
        v_flex()
            .child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .text_xs()
                    .text_color(palette.faint)
                    .child(tr("Move to")),
            )
            .children(rows)
            .into_any_element()
    }
}

/// A row of the chat menu's "Move to" list.
pub(super) struct MovePlace {
    /// Where a pick files the chat; None is Sessions.
    pub home: Option<Home>,
    pub name: SharedString,
    pub icon: Lucide,
    /// Every place that counts as this row: a repository's row holds each of its copies.
    members: Vec<Option<Home>>,
}

impl MovePlace {
    fn holds(&self, here: &Option<Home>) -> bool {
        self.members.contains(here)
    }
}

/// Sessions, the plain projects, then one row per repository (`repo_groups.rs`): a cloud session's copy of a repository
/// is not a place of its own. A pick files the chat under the group's lead, and the sidebar gathers filed chats from
/// every member, so it shows in the right group either way.
pub(super) fn move_places(plain: &[project_groups::PlainProject], projects: &[code::CodeProject]) -> Vec<MovePlace> {
    let mut places = vec![MovePlace {
        home: None,
        name: tr("Sessions"),
        icon: Lucide::Clock,
        members: vec![None],
    }];
    places.extend(plain.iter().map(|project| {
        let home = Some(Home::Plain(project.id.clone()));
        MovePlace {
            home: home.clone(),
            name: project.name.clone().into(),
            icon: Lucide::Folder,
            members: vec![home],
        }
    }));
    places.extend(
        super::repo_groups::group_projects(projects)
            .into_iter()
            .map(|repo| MovePlace {
                home: Some(Home::Code(repo.lead.id.clone())),
                name: repo.lead.name.clone().into(),
                icon: Lucide::FolderGit2,
                members: repo.ids().into_iter().map(|id| Some(Home::Code(id))).collect(),
            }),
    );
    places
}

#[cfg(test)]
mod tests {
    use super::{GroupsState, Home, move_places};
    use crate::project_groups::{Groups, load_at, save_at};

    #[test]
    fn a_read_that_failed_never_lets_a_save_drop_the_projects() {
        let dir = std::env::temp_dir().join(format!("nexus-groups-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-groups.json");
        let mut saved = Groups::default();
        saved.add("Launch", 1);
        save_at(&file, "org", &saved).unwrap();
        let good = std::fs::read(&file).unwrap();
        // The read fails once (a lock from a backup tool, say): the groups show empty.
        let mut state = GroupsState::default();
        assert!(state.take_load("org", Err("locked".into()), Some("org")).is_some());
        // Empty but for the default section, which the sessions with no folder need.
        let with_default = |mut groups: Groups| {
            groups.ensure_default_section(&crate::i18n::tr("General"));
            groups
        };
        assert_eq!(state.groups, with_default(Groups::default()));
        // A change over the empty groups, once the file reads again: nothing is written, the file's groups come back.
        state.groups.add("Other", 2);
        let notice = state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups));
        assert!(notice.is_some_and(|notice| notice.contains("didn't save") || notice.contains("wasn't saved")));
        assert_eq!(std::fs::read(&file).unwrap(), good);
        assert_eq!(state.groups, with_default(saved));
        // From then on saves run, and keep the projects.
        state.groups.add("Other", 2);
        assert_eq!(
            state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups)),
            None
        );
        let after = load_at(&file, "org").unwrap();
        assert_eq!(after.projects.len(), 2);
        assert_eq!(after.projects[0].name, "Launch");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signed in again, the Gateway projects draw before the account read: a folder put in a project then, and the offer
    /// closed then, are saved once the organization's file is read. A fresh computer has no file yet.
    #[test]
    fn a_pick_before_the_account_read_is_saved_once_it_reads() {
        let dir = std::env::temp_dir().join(format!("nexus-groups-early-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-groups.json");
        let _ = std::fs::remove_file(&file);
        let save = |state: &mut GroupsState| {
            state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups))
        };
        let mut state = GroupsState::default();
        state.groups.dismiss_import("scope-a");
        state.groups.set_gateway_link("l-web", "prj_web");
        assert_eq!(save(&mut state), None, "no notice: the pick waits");
        assert!(!file.exists(), "nothing to write to yet");
        assert!(state.unsaved);
        // The read: the file's groups, with the picks made before it, still to save.
        assert_eq!(state.take_load("org", load_at(&file, "org"), Some("org")), None);
        assert!(state.unsaved);
        assert_eq!(save(&mut state), None);
        let read = load_at(&file, "org").unwrap();
        assert_eq!(read.gateway_link("l-web"), Some("prj_web"));
        assert!(read.import_dismissed("scope-a"));
        assert!(!state.unsaved);
        // A later organization's read takes its own file only: the picks were this organization's.
        assert_eq!(state.take_load("org-b", load_at(&file, "org-b"), Some("org")), None);
        assert_eq!(state.groups.gateway_link("l-web"), None);
        assert!(!state.unsaved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// D146: picks made while organization A's projects showed never land in B's file, and a first read that fails
    /// keeps them until a read of A works.
    #[test]
    fn early_picks_go_only_to_their_organization_and_outlast_a_failed_read() {
        let dir = std::env::temp_dir().join(format!("nexus-groups-early-org-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-groups.json");
        let _ = std::fs::remove_file(&file);
        let picked = || {
            let mut state = GroupsState::default();
            state.groups.set_gateway_link("l-web", "prj_web");
            assert_eq!(state.save_with(|_| unreachable!(), |_, _| unreachable!()), None);
            state
        };
        // A's projects showed, and B's account arrived: B's file gets nothing.
        let mut state = picked();
        assert_eq!(state.take_load("org-b", load_at(&file, "org-b"), Some("org-a")), None);
        assert!(!state.unsaved);
        assert_eq!(state.groups.gateway_link("l-web"), None);
        // B's read, and B's saves, leave them waiting: the person goes back to A, and A's read takes them.
        assert_eq!(
            state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups)),
            None
        );
        assert_eq!(load_at(&file, "org-b").unwrap().gateway_link("l-web"), None);
        assert_eq!(state.take_load("org-a", load_at(&file, "org-a"), None), None);
        assert!(state.unsaved);
        assert_eq!(state.groups.gateway_link("l-web"), Some("prj_web"));
        // A's first read fails, then B's read works: the picks still wait for A.
        let mut state = picked();
        assert!(state.take_load("org-a", Err("locked".into()), Some("org-a")).is_some());
        assert_eq!(state.take_load("org-b", load_at(&file, "org-b"), None), None);
        assert!(!state.unsaved);
        assert!(state.early.is_some(), "A's picks outlast B's read");
        // A's first read fails: the picks wait. The next save reads A again, and writes them.
        let mut state = picked();
        assert!(state.take_load("org-a", Err("locked".into()), Some("org-a")).is_some());
        assert_eq!(state.groups.gateway_link("l-web"), None, "the groups show empty");
        let notice = state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups));
        assert!(
            notice.is_some(),
            "the change made over the empty groups is dropped, with why"
        );
        assert_eq!(load_at(&file, "org-a").unwrap().gateway_link("l-web"), Some("prj_web"));
        // Or the next account read of A works: the picks join it, still to save.
        let mut state = picked();
        assert!(state.take_load("org-a", Err("locked".into()), Some("org-a")).is_some());
        state.org = None;
        assert_eq!(state.take_load("org-a", load_at(&file, "org-a"), None), None);
        assert!(state.unsaved);
        assert_eq!(state.groups.gateway_link("l-web"), Some("prj_web"));
        // Or an agent's reread is the first read of A that works: the picks join it, still to save.
        let mut state = picked();
        assert!(state.take_load("org-a", Err("locked".into()), Some("org-a")).is_some());
        assert_eq!(state.reread(|org| load_at(&file, org)), None);
        assert!(state.early.is_none());
        assert!(state.unsaved);
        assert_eq!(state.groups.gateway_link("l-web"), Some("prj_web"));
        // An offer closed before a first read that failed saves with the next save, though no folder changed.
        let _ = std::fs::remove_file(&file);
        let mut state = GroupsState::default();
        state.groups.dismiss_import("scope-a");
        assert_eq!(state.save_with(|_| unreachable!(), |_, _| unreachable!()), None);
        assert!(state.take_load("org-a", Err("locked".into()), Some("org-a")).is_some());
        let _ = state.save_with(|org| load_at(&file, org), |org, groups| save_at(&file, org, groups));
        assert!(load_at(&file, "org-a").unwrap().import_dismissed("scope-a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A project pick whose save failed, or that was made over groups that didn't read, outlasts the next read.
    #[test]
    fn an_unsaved_pick_outlasts_a_reread_and_a_failed_read() {
        let dir = std::env::temp_dir().join(format!("nexus-groups-unsaved-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-groups.json");
        let load = |org: &str| load_at(&file, org);
        let save = |org: &str, groups: &Groups| save_at(&file, org, groups);
        let mut state = GroupsState::default();
        assert_eq!(state.take_load("org", load("org"), Some("org")), None);
        // The save fails; an agent's link then rereads the file, and saves.
        state.groups.set_gateway_link("l-a", "prj_a");
        assert!(state.save_with(load, |_, _| Err("disk full".into())).is_some());
        assert_eq!(state.reread(load), None);
        state.groups.set_gateway_link("l-b", "prj_b");
        assert_eq!(state.save_with(load, save), None);
        let read = load_at(&file, "org").unwrap();
        assert_eq!(
            (read.gateway_link("l-a"), read.gateway_link("l-b")),
            (Some("prj_a"), Some("prj_b"))
        );
        // A read fails, and a folder goes in a project over the empty groups: the next save, which reads, keeps it.
        assert!(state.take_load("org", Err("locked".into()), None).is_some());
        state.groups.set_gateway_link("l-c", "prj_c");
        assert_eq!(
            state.save_with(load, save),
            None,
            "the pick saved: nothing to make again"
        );
        assert_eq!(load_at(&file, "org").unwrap().gateway_link("l-c"), Some("prj_c"));
        // Or the next read of the organization works: the pick joins it, still to save.
        assert!(state.take_load("org", Err("locked".into()), None).is_some());
        state.groups.set_gateway_link("l-d", "prj_d");
        // Another failed read first: the pick still waits.
        assert!(state.take_load("org", Err("locked".into()), None).is_some());
        assert_eq!(state.groups.gateway_link("l-d"), Some("prj_d"));
        assert_eq!(state.take_load("org", load("org"), None), None);
        assert!(state.unsaved);
        assert_eq!(state.groups.gateway_link("l-d"), Some("prj_d"));
        assert_eq!(state.groups.gateway_link("l-c"), Some("prj_c"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::code::CodeProject;
    use crate::project_groups::PlainProject;

    fn project(id: &str, remote: &str, machine: Option<&str>) -> CodeProject {
        CodeProject {
            id: id.into(),
            name: remote.rsplit('/').next().unwrap_or(remote).into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec![remote.into()],
            sessions: Vec::new(),
            machine: machine.map(String::from),
            added_at: 0,
            empty_workspace: false,
        }
    }

    #[test]
    fn move_to_lists_a_repository_once_however_many_cloud_copies_it_has() {
        let plain = [PlainProject {
            id: "notes".into(),
            name: "Notes".into(),
            created_ms: 0,
        }];
        let nexus = "https://github.com/acme/nexus";
        let projects = [
            project("cloud-1", nexus, Some("m1")),
            project("local", nexus, None),
            project("cloud-2", nexus, Some("m2")),
            project("other", "https://github.com/acme/other", None),
        ];
        let places = move_places(&plain, &projects);
        let names: Vec<&str> = places.iter().map(|place| place.name.as_ref()).collect();
        assert_eq!(names, ["Sessions", "Notes", "nexus", "other"]);
        // A pick files under the lead (the local copy); a chat filed under any copy shows as already there.
        assert_eq!(places[2].home, Some(Home::Code("local".into())));
        assert!(places[2].holds(&Some(Home::Code("cloud-2".into()))));
        assert!(!places[3].holds(&Some(Home::Code("cloud-2".into()))));
        assert!(places[0].holds(&None));
    }
}
