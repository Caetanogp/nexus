//! The workspace's dispatcher: what a palette row, a tray row or an agent asks of the window, and the one place each
//! of them runs. The palette (`search.rs`) and an agent's window commands (`windows/agent.rs`) both go through
//! [`Workspace::dispatch`] with a [`Target`], so an agent's "open this session" runs the very code a palette row does.
//!
//! Every tray row but Ask Nexus acts on an app window, never on the quick panel: New Chat starts a chat, Settings…
//! opens Settings › This computer, and Check for Updates… opens it at Desktop updates. A window opened for the row
//! waits for its sign-in (a recent chat) or its account (the others) and does the row then, in place of its landing.

use gpui_kit::*;
use nexus_workbench::app_actions::{self, WindowCommand};
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::chat_menu::ChatMenu;
use super::org_menu::Org;
use super::search::{Entry, Go};
use super::session_menu::{MenuPage, SessionMenu};
use super::side_pane::Command as WorkbenchCommand;
use super::slash;
use super::{Auth, SettingsSection, View, Workspace};
use crate::gateway::SearchHit;
use crate::model::SessionSummary;
use crate::pages::PageId;
use crate::tray::{Command, MenuState};
use crate::workspace::overlay::Overlay;
use nexus_workbench::api::UpdateArgs;
use nexus_workbench::scripts::ProjectScript;

/// The Settings field Check for Updates… opens at (`settings_registry.rs`).
const UPDATES_FIELD: &str = "desktop-updates";

/// A tray row a window does, kept while the window waits for it (`Workspace::tray_pending`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TrayPlace {
    /// A recent chat, or the chat the panel left: opened once signed in.
    Session(SessionSummary),
    /// New Chat: a new chat, the composer focused.
    NewChat,
    /// Settings…: Settings › This computer.
    Settings,
    /// Check for Updates…, or a refused Restart to Update: Settings › This computer at Desktop updates.
    Updates,
}

impl TrayPlace {
    /// The place a tray row asks of a window. None for the rows the app does (`windows.rs`).
    pub(crate) fn of(command: Command) -> Option<TrayPlace> {
        match command {
            Command::Session { id, title } => Some(TrayPlace::Session(SessionSummary {
                id,
                title,
                day: None,
                at_ms: None,
            })),
            Command::NewChat => Some(TrayPlace::NewChat),
            Command::Settings => Some(TrayPlace::Settings),
            Command::CheckForUpdates | Command::RestartToUpdate => Some(TrayPlace::Updates),
            Command::Feedback
            | Command::Open
            | Command::NewWindow
            | Command::Panel
            | Command::TogglePanel
            | Command::Record
            | Command::RecordCancel
            | Command::Quit => None,
        }
    }

    /// Whether the window can go there now. A chat needs the sign-in. The others wait for the account too, so the
    /// window's landing (`last_place.rs`) does not replace them.
    pub(crate) fn ready(&self, signed_in: bool, account: bool) -> bool {
        match self {
            TrayPlace::Session(_) => signed_in,
            TrayPlace::NewChat | TrayPlace::Settings | TrayPlace::Updates => signed_in && account,
        }
    }
}

/// What a palette row opens or does: the workspace runs it in [`Workspace::dispatch`].
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Target {
    Entry(Entry),
    /// A Gateway chat, by its id.
    Chat(String),
    /// A Code session of this computer, by its id.
    Code(String),
    /// A Gateway result.
    Hit(Box<SearchHit>),
    /// An action on the open session, as its menu has it.
    Session(SessionAction),
    /// Another organization.
    Org(Org),
    /// A Settings page, from a settings search hit.
    Setting(SettingsSection),
    SettingField(SettingsSection, &'static str),
    /// A setting this build does not draw: its Nexus UI page and control, in the browser.
    SettingOnWeb(String),
    /// Hand the typed text off to the Assistant, which sends it to Nexus.
    HandOff(String),
    /// One of the Assistant's own views, from an "Nexus › …" settings row (A24·e).
    AssistantView(crate::pages::PageId),
    /// A row that only informs (the shortcuts sheet).
    Info,
    /// A new Code session in a project, by its id.
    NewIn(String),
    /// Add a folder as a project.
    AddProject,
    /// The New project dialog (`new_project.rs`).
    NewProject,
    /// Pin (true) or unpin a project, by its id.
    PinProject(String, bool),
    /// A Nexus slash command's control (`slash.rs`).
    Slash(slash::Action),
    /// Run a project command in a new terminal of a session's folder, by the session's id.
    RunCommand(String, ProjectScript),
    /// Settings › Worktrees, where the project's commands are edited.
    EditCommands,
    CopyPromptLink,
    /// Fold (true) or unfold a project in the sidebar, by its group's lead id, as a click on its head does.
    FoldProject(String, bool),
    /// A Workbench command (`side_pane.rs`), as the palette's Workbench rows and their shortcuts run it.
    Workbench(WorkbenchCommand),
}

/// What the open session's menu offers (`session_menu.rs`, `chat_menu.rs`); each runs the menu's own function.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum SessionAction {
    /// The chat's Share sheet (`chat_share.rs`).
    Share,
    Rename,
    Pin(bool),
    Archive(bool),
    Unsnooze,
    CopyBranch(String),
    CopyMarkdown,
    Download,
    Delete,
    /// Find in the open Code session (`code_find.rs`).
    Find,
    OpenFile,
    SearchFiles,
    /// Stop the agent's turn.
    Stop,
    /// Snooze the session until this time (ms).
    Snooze(i64),
    /// Back from Settled into the list; a merge won't settle it again.
    KeepInList,
}

impl Workspace {
    /// A tray row that works in the window.
    pub(crate) fn on_tray(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        // The window's feedback dialog.
        if command == Command::Feedback {
            if self.account_gateway().is_some() {
                self.open_feedback(window, cx);
            } else {
                self.show_notice("Sign in to send feedback.", None, std::time::Duration::from_secs(8), cx);
            }
            return;
        }
        if let Some(place) = TrayPlace::of(command) {
            self.go_tray(place, window, cx);
        }
    }

    /// Go to `place` now, or once the window is ready for it ([`Workspace::tray_ready`]).
    pub(crate) fn go_tray(&mut self, place: TrayPlace, window: &mut Window, cx: &mut Context<Self>) {
        if self.tray_place_ready(&place, cx) {
            self.tray_go_now(place, window, cx);
        } else {
            self.tray_pending = Some(place);
        }
    }

    /// The sign-in or the account came back: the row kept for it goes now. Answers whether one went.
    pub(super) fn tray_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.tray_pending.take() {
            Some(place) if self.tray_place_ready(&place, cx) => {
                self.tray_go_now(place, window, cx);
                true
            }
            kept => {
                self.tray_pending = kept;
                false
            }
        }
    }

    fn tray_place_ready(&self, place: &TrayPlace, cx: &App) -> bool {
        (self.is_local() && !matches!(place, TrayPlace::Session(_)))
            || place.ready(
                matches!(self.auth, Auth::SignedIn),
                self.org_scope.account(cx).is_some(),
            )
    }

    fn tray_go_now(&mut self, place: TrayPlace, window: &mut Window, cx: &mut Context<Self>) {
        let computer = SettingsSection::Page(PageId::DesktopApp);
        match place {
            TrayPlace::Session(session) => self.open(&session, window, cx),
            TrayPlace::NewChat if self.is_local() => self.start_new_session(window, cx),
            TrayPlace::NewChat => self.start_new_session(window, cx),
            TrayPlace::Settings => self.open_settings(computer, window, cx),
            TrayPlace::Updates => self.open_settings_field(computer, UPDATES_FIELD, window, cx),
        }
    }

    /// Run one of the open session's actions: the same functions its menu calls.
    fn run_session_action(&mut self, action: SessionAction, window: &mut Window, cx: &mut Context<Self>) {
        match (&self.view, action) {
            (View::Code(open), action) => {
                let id = open.id.clone();
                let args = |args: UpdateArgs| UpdateArgs {
                    thread_id: id.clone(),
                    ..args
                };
                match action {
                    SessionAction::Rename => self.start_rename(&id, true, window, cx),
                    SessionAction::Find => self.open_code_find(window, cx),
                    SessionAction::OpenFile => self.open_file_picker(super::file_picker::Mode::Files, window, cx),
                    SessionAction::SearchFiles => self.open_file_picker(super::file_picker::Mode::Search, window, cx),
                    SessionAction::Pin(pinned) => self.change_session(
                        args(UpdateArgs {
                            pinned: Some(pinned),
                            ..UpdateArgs::default()
                        }),
                        cx,
                    ),
                    SessionAction::Archive(archived) => self.change_session(
                        args(UpdateArgs {
                            archived: Some(archived),
                            ..UpdateArgs::default()
                        }),
                        cx,
                    ),
                    SessionAction::Unsnooze => self.change_session(
                        args(UpdateArgs {
                            snoozed_until: Some(0),
                            ..UpdateArgs::default()
                        }),
                        cx,
                    ),
                    SessionAction::CopyBranch(branch) => crate::ui::clipboard::write(branch, cx),
                    SessionAction::Stop => self.stop(window, cx),
                    SessionAction::Snooze(at) => self.change_session(
                        args(UpdateArgs {
                            snoozed_until: Some(at),
                            ..UpdateArgs::default()
                        }),
                        cx,
                    ),
                    SessionAction::KeepInList => self.change_session(
                        args(UpdateArgs {
                            keep_listed: Some(true),
                            ..UpdateArgs::default()
                        }),
                        cx,
                    ),
                    // Deleting asks first, in the top bar's menu, as everywhere else.
                    SessionAction::Delete => {
                        self.remember_session_anchor(&id, true, cx);
                        self.open_overlay(Overlay::SessionMenu(SessionMenu {
                            id,
                            page: MenuPage::Delete,
                            in_title: true,
                        }));
                    }
                    SessionAction::CopyMarkdown | SessionAction::Download | SessionAction::Share => {}
                }
            }
            (View::Chat, action) => {
                let Some(id) = self.open_chat.head(cx).id().map(String::from) else {
                    return;
                };
                match action {
                    SessionAction::Rename => self.start_chat_rename(window, cx),
                    SessionAction::Archive(archived) => self.set_chat_archived(id, archived, cx),
                    SessionAction::CopyMarkdown => self.export_chat(false, cx),
                    SessionAction::Download => self.export_chat(true, cx),
                    SessionAction::Delete => self.open_overlay(Overlay::ChatMenu(ChatMenu::Delete)),
                    SessionAction::Share => self.open_chat_share(window, cx),
                    SessionAction::Find => self.open_find(window, cx),
                    SessionAction::Pin(_)
                    | SessionAction::Unsnooze
                    | SessionAction::CopyBranch(_)
                    | SessionAction::OpenFile
                    | SessionAction::SearchFiles
                    | SessionAction::Stop
                    | SessionAction::Snooze(_)
                    | SessionAction::KeepInList => {}
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn copy_prompt_link(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.view, View::NewCode) {
            return;
        }
        let text = self.composer.text.read(cx).value();
        if text.trim().is_empty() {
            self.composer
                .pass_note("Write the prompt first: the link carries it.", cx);
            cx.notify();
            return;
        }
        let remotes = self
            .code_form
            .project
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| &project.id == id))
            .map(|project| project.remotes.as_slice())
            .unwrap_or_default();
        let written = crate::links::write(
            &text,
            remotes.iter().map(String::as_str),
            self.code_form.agent,
            self.code_form.model.as_deref(),
        );
        cx.write_to_clipboard(ClipboardItem::new_string(written.link));
        let copied: SharedString = if written.cut {
            format!(
                "Prompt link copied. It keeps the prompt's first {} characters.",
                crate::links::MAX_PROMPT
            )
            .into()
        } else {
            "Prompt link copied".into()
        };
        self.composer.pass_note(copied, cx);
        cx.notify();
    }

    /// Do what `target` asks: the one place a palette row runs, and an agent's window command with it
    /// (`windows/agent.rs`).
    pub(super) fn dispatch(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Info => {}
            Target::Session(action) => self.run_session_action(action, window, cx),
            Target::NewIn(project) => self.open_new_code_in(project, window, cx),
            Target::AddProject => self.open_project_dialog(None, window, cx),
            Target::NewProject => self.open_new_project(window, cx),
            Target::PinProject(project, pinned) => self.update_project(project, Some(pinned), None, cx),
            Target::Slash(action) => self.run_slash_action(action, window, cx),
            Target::RunCommand(id, script) => self.run_project_command(&id, &script, window, cx),
            Target::EditCommands => self.edit_project_commands(window, cx),
            Target::CopyPromptLink => self.copy_prompt_link(cx),
            Target::Org(org) => self.switch_org(&org, window, cx),
            Target::Setting(section) => self.open_settings(section, window, cx),
            Target::SettingField(section, anchor) => self.open_settings_field(section, anchor, window, cx),
            Target::SettingOnWeb(path) => self.open_in_browser(&path, cx),
            Target::HandOff(text) => self.hand_off(text, window, cx),
            Target::AssistantView(id) => self.open_assistant(id, window, cx),
            Target::FoldProject(lead, folded) => self
                .sidebar
                .edit(cx, |sidebar, cx| sidebar.fold_project(&lead, folded, cx)),
            Target::Workbench(command) => self.run_workbench(command, window, cx),
            Target::Entry(entry) => match entry.go {
                Go::NewChat => self.start_new_session(window, cx),
                Go::ToggleSidebar => self.toggle_sidebar(cx),
                Go::Workbench(command) => self.run_workbench(command, window, cx),
                Go::Shortcuts | Go::Orgs => {}
                Go::App(id) => self.run_bare_app_action(id, window, cx),
                Go::Page("models") => self.open_models(window, cx),
                Go::Page("settings/preferences") => self.open_settings(SettingsSection::Appearance, window, cx),
                Go::Page("settings/api-keys") => self.open_settings(SettingsSection::ApiKeys, window, cx),
                Go::Page("library") => self.open_library(window, cx),
                Go::Page("notifications") => self.open_inbox(window, cx),
                Go::Page("docs") => self.open_docs(String::new(), cx),
                Go::Page("issues") => self.open_issues(cx),
                Go::Page(path) => {
                    // A page drawn here opens here: Usage's tabs open Usage.
                    let page = path.split('/').next().filter(|first| *first == "usage").unwrap_or(path);
                    match crate::pages::PageId::from_web_path(page) {
                        Some(id) => self.open_native(id, window, cx),
                        None => self.open_in_browser(path, cx),
                    }
                }
            },
            Target::Chat(id) => {
                if let Some(chat) = self.chat_sessions.state(cx).find(&id).cloned() {
                    self.open(&chat, window, cx);
                }
            }
            Target::Code(id) => self.open_code(&id, window, cx),
            Target::Hit(hit) => {
                let hit = *hit;
                if hit.entity == "session"
                    && let Some(chat) = self.chat_sessions.state(cx).find(&hit.id).cloned()
                {
                    self.open(&chat, window, cx);
                } else if hit.entity == "session" {
                    let chat = crate::model::SessionSummary {
                        id: hit.id.clone(),
                        title: hit.title.clone(),
                        day: None,
                        at_ms: None,
                    };
                    self.open(&chat, window, cx);
                } else if hit.entity == "artifact" {
                    let Some(account) = self.account_gateway() else { return };
                    // In the Workbench's Artifacts tab, as a Code session opens it.
                    self.page_open.auto = false;
                    // The engine starts while Gateway answers with the page's address.
                    crate::web::warm();
                    account.frame_artifact(hit.id.clone(), hit.url.clone());
                } else if hit.entity == "model" {
                    self.open_models(window, cx);
                } else {
                    // People and teams: their pages are org admin, still in the browser.
                    crate::external_link::open(&format!("{}{}", self.gateway.site_url(), hit.url), cx);
                }
            }
        }
    }

    /// A catalog action's own palette row (`app_actions::bare`): the command an agent's call would send, run here
    /// through [`Workspace::on_window_command`]. A refusal shows as a notice.
    fn run_bare_app_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = app_actions::action(id).and_then(app_actions::window::bare_command) else {
            log::warn!("palette: {id} is not a window action");
            return;
        };
        if let Err(error) = command.and_then(|command| self.on_window_command(&command, window, cx)) {
            self.show_notice(error.message, None, std::time::Duration::from_secs(8), cx);
        }
    }

    /// Whether this window shows session `thread`: an agent's window command for it comes here first.
    pub(crate) fn shows_session(&self, thread: &str) -> bool {
        matches!(&self.view, View::Code(view) if view.id == thread)
    }

    /// An agent's window command, which the store's owner already checked (`windows/agent.rs`). Each change runs
    /// through [`Workspace::dispatch`], as the palette's row or the person's click would, and answers what changed.
    pub(crate) fn on_window_command(
        &mut self,
        command: &WindowCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, OrchError> {
        match command {
            WindowCommand::Read => Ok(json!({
                "view": view_state(&self.view),
                "side_pane": self.workbench_visible(),
                "sidebar": self.sidebar.open,
                (app_actions::window::READ_SERVERS): self.servers.iter().map(server_state).collect::<Vec<_>>(),
            })),
            WindowCommand::FoldProjects { project_ids, folded } => {
                // The sidebar folds a repository's group by its lead; the agent names store projects.
                let leads: Vec<(String, String)> = {
                    let groups = super::repo_groups::group_projects(&self.projects);
                    project_ids
                        .iter()
                        .map(|id| {
                            let lead = groups
                                .iter()
                                .find(|group| group.members.iter().any(|member| &member.id == id))
                                .map_or_else(|| id.clone(), |group| group.lead.id.clone());
                            (id.clone(), lead)
                        })
                        .collect()
                };
                let mut changed = Vec::new();
                let mut done: Vec<&str> = Vec::new();
                for (id, lead) in &leads {
                    if done.contains(&lead.as_str()) {
                        continue;
                    }
                    done.push(lead);
                    let before = self.sidebar.state(cx).folded_projects.contains(lead);
                    self.dispatch(Target::FoldProject(lead.clone(), *folded), window, cx);
                    if self.sidebar.state(cx).folded_projects.contains(lead) != before {
                        changed.push(id.clone());
                    }
                }
                Ok(json!({ "changed": changed, "folded": folded }))
            }
            WindowCommand::OpenSession { session_id } => {
                let before = view_state(&self.view);
                self.dispatch(Target::Code(session_id.clone()), window, cx);
                if !self.shows_session(session_id) {
                    return Err(OrchError::new(
                        OrchCode::Failed,
                        "The Nexus window did not open that session.",
                    ));
                }
                let view = view_state(&self.view);
                Ok(json!({ "changed": view != before, "view": view }))
            }
            WindowCommand::OpenSettings { section } => {
                let path = format!("/settings/{section}");
                let target = if let Some((found, anchor)) = super::settings_registry::resolve_field(&path) {
                    Target::SettingField(found, anchor)
                } else if let Some(found) = self.resolve_settings_section(&path) {
                    Target::Setting(found)
                } else {
                    let pages: Vec<&str> = super::settings_registry::Dest::ALL
                        .into_iter()
                        .map(|dest| dest.slug())
                        .collect();
                    return Err(OrchError::new(
                        OrchCode::BadInput,
                        format!("No Settings page is {section}. The pages: {}.", pages.join(", ")),
                    ));
                };
                let before = view_state(&self.view);
                self.dispatch(target, window, cx);
                let view = view_state(&self.view);
                if view["kind"] != "settings" {
                    return Err(OrchError::new(
                        OrchCode::Failed,
                        "The Nexus window did not open Settings.",
                    ));
                }
                Ok(json!({ "changed": view != before, "view": view }))
            }
            WindowCommand::SidePane { open } => {
                let was = self.workbench_visible();
                let want = open.unwrap_or(!was);
                if want != was {
                    self.dispatch(Target::Workbench(WorkbenchCommand::Toggle), window, cx);
                }
                let now = self.workbench_visible();
                if now != want {
                    return Err(OrchError::new(
                        OrchCode::Failed,
                        "The side pane can't show here: open a session first.",
                    ));
                }
                Ok(json!({ "open": now, "changed": now != was }))
            }
            // The Settings controls' own getters and setters (`agent_settings.rs`).
            WindowCommand::ReadSettings { keys } => {
                super::agent_settings::read(self, keys, crate::managed::policy(), cx)
            }
            WindowCommand::SetSetting { key, value } => {
                super::agent_settings::set(self, key, value, crate::managed::policy(), window, cx)
            }
            WindowCommand::ThemeLayout { on } => super::theme_layout::set(*on, cx),
            WindowCommand::LinkFolder {
                project_id,
                gateway_project_id,
                restore,
                if_rev,
            } => super::agent_folder_link::link(self, project_id, Some(gateway_project_id), *restore, *if_rev, cx),
            WindowCommand::UnlinkFolder { project_id, if_rev } => {
                super::agent_folder_link::link(self, project_id, None, false, *if_rev, cx)
            }
            // It answers once the project is made, so it comes through `agent_create_project` (`windows/agent.rs`).
            WindowCommand::CreateProject { .. } => Err(OrchError::new(
                OrchCode::BadInput,
                "project.create runs through do_app_action.",
            )),
        }
    }

    /// Show who is signed in and the recent chats in the tray's menu.
    pub(super) fn sync_tray(&self, cx: &mut App) {
        let signed_in = matches!(self.auth, Auth::SignedIn);
        let shortcut = crate::prefs::shortcut(cx).1.active;
        let record_shortcut = crate::prefs::shortcut_of(cx, nexus_desktop_core::prefs::Slot::Record)
            .1
            .active;
        crate::tray::sync(
            cx,
            MenuState::new(signed_in, self.chat_sessions.state(cx).list())
                .with_shortcut(shortcut)
                .with_record(crate::record::available(), record_shortcut),
        );
    }
}

/// What the main area shows, as `window.read` tells an agent: `{"kind"}`, with the session's id, the Settings section
/// (`<page>#<section>`, as a `nexus://settings/` link names it) or the page.
pub(super) fn view_state(view: &View) -> Value {
    let kind = |kind: &str| json!({ "kind": kind });
    match view {
        View::Chat => kind("chat"),
        View::Code(view) if view.is_draft() => kind("new_session"),
        View::Code(view) => json!({"kind": "session", "id": view.id}),
        View::NewCode => kind("new_session"),
        View::Library => kind("library"),
        View::Inbox => kind("inbox"),
        View::TeamSessions => kind("team_sessions"),
        View::Docs => kind("docs"),
        View::Issues => kind("issues"),
        View::Models => kind("models"),
        View::Settings(section) => json!({"kind": "settings", "section": settings_address(*section)}),
        View::Page(page) => json!({"kind": "page", "page": page.web_path()}),
        View::Pull(_) => kind("pull_request"),
        View::Resources(_) => kind("resources"),
        View::Bot(_) => kind("bot"),
    }
}

/// One server, as `window.read` tells an agent: the id the app made, the connection state, the retry wait and the busy
/// count. Nothing else goes: a blank label makes the name the ssh destination, an error can name the host, and a
/// connected host has its own name.
fn server_state(server: &crate::machines::ServerView) -> Value {
    use nexus_remote::machine::Status;
    let (state, retry_in_secs) = match &server.status {
        Status::Connecting { .. } => ("connecting", None),
        Status::Connected { .. } => ("connected", None),
        Status::NeedsUpdate { .. } => ("needsUpdate", None),
        Status::Updating => ("updating", None),
        Status::Unreachable { retry_in_secs, .. } => ("unreachable", Some(*retry_in_secs)),
        Status::Closed => ("closed", None),
    };
    json!({"id": server.id, "state": state, "retryInSecs": retry_in_secs, "busy": server.busy})
}

/// A Settings section's address: its page's slug, then its anchor when it has one (`computer#servers`).
fn settings_address(section: SettingsSection) -> String {
    match (section.dest().slug(), section.anchor()) {
        (page, "") => page.to_string(),
        (page, anchor) => format!("{page}#{anchor}"),
    }
}
