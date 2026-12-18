//! The search palette (Cmd+K, Ctrl+K, or the sidebar's Search), as the Nexus app's
//! (`ui/src/components/nexus-ui/search/palette.tsx`, `palette.css`, v5's `find-artifacts.css`): a dim over the window, a
//! 640px dialog 96px from the top with the query on top, then groups of rows. With no query it offers places, the
//! latest sessions and a few actions; typing matches them here and asks Gateway (`GET /v1/search`) for chats,
//! artifacts, people, teams and models. Every setting the query names shows in a Settings group
//! (`settings_search.rs`, as `sources.ts`'s `settingsItems`). Up and Down move (wrapping), Tab jumps a group, Enter
//! opens, Esc closes.
//!
//! In a Code session it also offers the Nexus app's Code actions (`desktop/src/workbench/palette.tsx`): Stop the agent's
//! turn, the snooze presets, Keep in list, Pin project, Add a project, the slash commands' controls, and a New session
//! row for each project. A session on this computer runs its
//! project commands from here ("Run <name>"), and Edit project commands opens Settings › Worktrees.
//!
//! With typed text and the Assistant here, the first row hands the text off to Nexus (brand v5 A21·e): "Delegate
//! “<text>”", with ⌘J (Ctrl+J), which does the same from the field.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

pub(super) use super::dispatch::{SessionAction, Target};
use super::palette_view::{PaletteEvent, PaletteSource, SearchPalette};
use super::side_pane::Command;
use super::slash;
use super::{View, Workspace};
use crate::code;
use crate::gateway::SearchHit;
use crate::pages::PageId;
use crate::palette::Palette;
use nexus_workbench::{app_actions, scripts};

/// Gateway is asked once typing pauses this long (`DEBOUNCE_MS`).
pub(super) const DEBOUNCE: Duration = Duration::from_millis(120);
/// Rows per group.
pub(super) const PER_GROUP: usize = 6;

/// The open palette and the hold on what it says (dropped with it).
pub(super) struct PaletteOpen {
    pub(super) entity: Entity<SearchPalette>,
    _events: Subscription,
}

impl PaletteOpen {
    /// The palette over `source`, with the window listening for what it asks.
    pub(super) fn new(source: PaletteSource, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let entity = cx.new(|cx| SearchPalette::new(source, window, cx));
        let events = cx.subscribe_in(&entity, window, |this, _, event: &PaletteEvent, window, cx| {
            this.on_palette_event(event.clone(), window, cx)
        });
        Self {
            entity,
            _events: events,
        }
    }
}

/// A place or an action the palette offers (`sources.ts`'s `PAGES` and `ACTIONS`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Entry {
    pub(super) title: &'static str,
    pub(super) sub: Option<&'static str>,
    pub(super) keywords: &'static str,
    pub(super) icon: Lucide,
    pub(super) go: Go,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Go {
    NewChat,
    ToggleSidebar,
    /// A page of Nexus UI, opened in the browser (under `/app/<org>/`).
    Page(&'static str),
    /// A Workbench command (`side_pane.rs`).
    Workbench(Command),
    /// The shortcuts sheet (the `?` scope).
    Shortcuts,
    /// The organizations (the `@` scope).
    Orgs,
    /// An action of the catalog (`nexus_workbench::app_actions`), by its id, as an agent runs it.
    App(&'static str),
}

const PAGES: &[Entry] = &[
    entry("Chat", None, "home new session", Lucide::MessageSquare, Go::NewChat),
    entry(
        "Artifacts",
        None,
        "library artifacts shared pages links",
        Lucide::Library,
        Go::Page("library"),
    ),
    entry(
        "Inbox",
        None,
        "notifications needs you unread approvals alerts",
        Lucide::Inbox,
        Go::Page("notifications"),
    ),
    entry(
        "Docs",
        None,
        "documentation help guide reference cli api",
        Lucide::BookOpen,
        Go::Page("docs"),
    ),
    entry(
        "Issues",
        Some("Linear"),
        "linear issues tickets triage assigned start session",
        Lucide::ListTodo,
        Go::Page("issues"),
    ),
    entry(
        "Usage",
        Some("Gateway"),
        "analytics spend usage reports cost",
        Lucide::ChartColumn,
        Go::Page("usage"),
    ),
    entry(
        "All sessions",
        None,
        "chats history",
        Lucide::MessageSquare,
        Go::Page("sessions"),
    ),
    entry(
        "Overview",
        Some("Gateway"),
        "gateway organization agent sessions",
        Lucide::LayoutGrid,
        Go::Page("overview"),
    ),
    entry(
        "Spend limits",
        Some("Usage"),
        "spend budget balance cost set limit monthly",
        Lucide::Coins,
        Go::Page("usage/limits"),
    ),
    entry(
        "Calls",
        Some("Usage"),
        "observe usage spend calls export",
        Lucide::Eye,
        Go::Page("usage/calls"),
    ),
    entry(
        "Models",
        Some("Gateway"),
        "explorer catalog policies prices allow deny model policy",
        Lucide::Cpu,
        Go::Page("models"),
    ),
    entry(
        "Teams",
        Some("Settings"),
        "groups tree",
        Lucide::UsersRound,
        Go::Page("settings/teams"),
    ),
    entry(
        "Members",
        Some("Settings"),
        "people invitations roles invite member email add person",
        Lucide::Users,
        Go::Page("settings/members"),
    ),
    entry(
        "Repositories",
        Some("Settings"),
        "github",
        Lucide::FolderGit2,
        Go::Page("settings/repositories"),
    ),
    entry(
        "API keys",
        Some("Settings"),
        "tokens create api key ci script",
        Lucide::KeyRound,
        Go::Page("settings/api-keys"),
    ),
    entry(
        "Audit log",
        Some("Settings"),
        "log changes who",
        Lucide::ScrollText,
        Go::Page("settings/audit"),
    ),
    entry(
        "Settings",
        None,
        "preferences theme dark light appearance",
        Lucide::Settings,
        Go::Page("settings/preferences"),
    ),
];

pub(super) const ACTIONS: &[Entry] = &[
    entry(
        "New session",
        None,
        "new chat session ask start conversation",
        Lucide::SquarePen,
        Go::NewChat,
    ),
    entry(
        "Toggle sidebar",
        None,
        "hide show sidebar panel",
        Lucide::PanelLeft,
        Go::ToggleSidebar,
    ),
    entry(
        "Keyboard shortcuts",
        None,
        "keys keybindings hotkeys help cheatsheet",
        Lucide::SquareTerminal,
        Go::Shortcuts,
    ),
    entry(
        "Switch organization",
        None,
        "org company workspace account change",
        Lucide::Users,
        Go::Orgs,
    ),
];

/// The Workbench's commands, as Cursor's panel commands. Toggle workbench is the catalog's (`side_pane.toggle`):
/// [`entries`] puts it first.
const WORKBENCH: &[Entry] = &[
    entry(
        "New terminal",
        None,
        "terminal shell console workbench",
        Lucide::SquareTerminal,
        Go::Workbench(Command::NewTerminal),
    ),
    entry(
        "Open browser",
        None,
        "browser web localhost preview workbench",
        Lucide::Globe,
        Go::Workbench(Command::Browser),
    ),
    entry(
        "Show changes",
        None,
        "changes diff git commit workbench",
        Lucide::FileDiff,
        Go::Workbench(Command::Changes),
    ),
    entry(
        "Show files",
        None,
        "files tree folder workbench",
        Lucide::Files,
        Go::Workbench(Command::Files),
    ),
    entry(
        "Expand workbench",
        None,
        "maximize full screen workbench restore",
        Lucide::Maximize2,
        Go::Workbench(Command::Maximize),
    ),
    entry(
        "Reset layout",
        None,
        "reset layout terminal bottom panel default view",
        Lucide::RotateCcw,
        Go::Workbench(Command::ResetLayout),
    ),
];

/// The palette groups the catalog's rows may join, with the rows only the palette has.
pub(super) const GROUPS: [(&str, &[Entry]); 2] = [("Actions", ACTIONS), ("Workbench", WORKBENCH)];

/// Group `group`'s rows: the catalog's actions that run as they are first (`app_actions::bare`), then the palette's
/// own. A new catalog action with a palette title shows here with no other change.
pub(super) fn entries(group: &str) -> Vec<Entry> {
    let own = match group {
        // Without the bottom panel, Workbench has no Reset layout ([`workbench`]).
        "Workbench" => workbench(),
        _ => GROUPS
            .iter()
            .find(|(name, _)| *name == group)
            .map_or(&[][..], |(_, own)| *own),
    };
    // The worn theme's web page, while it has one: the person opens it here first (`theme_layout.rs`).
    let theme_page = (group == "Workbench" && super::theme_layout::page().is_some()).then_some(THEME_PAGE);
    app_actions::bare()
        .filter(|(_, ui)| ui.group == group)
        .map(|(action, ui)| entry(ui.title, None, ui.keywords, app_icon(action.id), Go::App(action.id)))
        .chain(own.iter().copied())
        .chain(theme_page)
        .collect()
}

const THEME_PAGE: Entry = entry(
    "Open the theme's page",
    Some("Browser"),
    "theme page web browser research",
    Lucide::Globe,
    Go::Workbench(Command::ThemePage),
);

/// A catalog action's icon in the palette.
fn app_icon(id: &str) -> Lucide {
    match id {
        "side_pane.toggle" => Lucide::PanelRight,
        "session.archive" => Lucide::Archive,
        "session.restore" => Lucide::ArchiveRestore,
        "session.pin" | "project.pin" => Lucide::Pin,
        "session.rename" => Lucide::Pencil,
        "session.snooze" => Lucide::AlarmClock,
        "session.delete" => Lucide::Trash,
        "layout.theme" => Lucide::RotateCcw,
        _ => Lucide::SquareTerminal,
    }
}

/// A catalog action's palette title, else its id.
pub(super) fn app_title(id: &'static str) -> &'static str {
    app_actions::action(id)
        .and_then(|action| action.ui)
        .map_or(id, |ui| ui.title)
}

/// The keys of the shortcut that runs catalog action `id`, as the person has them; None when it has none.
pub(super) fn app_keys(id: &str) -> Option<String> {
    let shortcut = app_actions::action(id)?.ui?.shortcut?;
    crate::key_bindings::keystroke(shortcut).map(|keys| crate::shortcut_label::keys(&keys).join(" "))
}

/// [`WORKBENCH`] as this launch has it: Reset layout, the last entry, is the bottom panel's, so it goes when that panel
/// is off.
fn workbench() -> &'static [Entry] {
    match WORKBENCH.split_last() {
        Some((last, rest))
            if !crate::services::config::bottom_panel_enabled()
                && matches!(last.go, Go::Workbench(Command::ResetLayout)) =>
        {
            rest
        }
        _ => WORKBENCH,
    }
}

const fn entry(title: &'static str, sub: Option<&'static str>, keywords: &'static str, icon: Lucide, go: Go) -> Entry {
    Entry {
        title,
        sub,
        keywords,
        icon,
        go,
    }
}

/// A row: its group, look and target.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub(super) group: SharedString,
    pub(super) icon: Lucide,
    pub(super) title: SharedString,
    pub(super) sub: Option<SharedString>,
    pub(super) keys: Option<SharedString>,
    pub target: Target,
}

/// `rows` that match `query`, best first, with the group's best score.
pub(super) fn scored(rows: Vec<Row>, query: &str) -> (f32, Vec<Row>) {
    let mut found: Vec<(f32, Row)> = rows
        .into_iter()
        .filter_map(|row| {
            let best = score(&row.title, query)
                .into_iter()
                .chain(
                    row.sub
                        .as_ref()
                        .and_then(|sub| score(sub, query))
                        .map(|value| value * 0.7),
                )
                .fold(None, |best: Option<f32>, value| {
                    Some(best.map_or(value, |best| best.max(value)))
                })?;
            Some((best, row))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    (
        found.first().map_or(0., |(best, _)| *best),
        found.into_iter().take(PER_GROUP).map(|(_, row)| row).collect(),
    )
}

/// A snooze preset's palette row: "Snooze for 1 hour", "Snooze until tonight", as the Nexus app words it.
fn snooze_title(label: &str) -> String {
    let mut letters = label.chars();
    match letters.next() {
        Some(first) => format!("Snooze {}{}", first.to_lowercase(), letters.as_str()),
        None => "Snooze".into(),
    }
}

/// How well `query` matches `text` (`sources.ts`'s scoring, simplified): 1 exact, ~0.9 prefix, ~0.8 word start,
/// 0.65 inside, 0.5 every word inside, else none.
pub(super) fn score(text: &str, query: &str) -> Option<f32> {
    let text = text.to_lowercase();
    if text == query {
        Some(1.)
    } else if text.starts_with(query) {
        Some(0.9)
    } else if text
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(query))
    {
        Some(0.8)
    } else if text.contains(query) {
        Some(0.65)
    } else if query.split_whitespace().all(|word| text.contains(word)) {
        Some(0.5)
    } else {
        None
    }
}

impl Workspace {
    /// What the palette searches, read now: it gets a copy, so typing in it never reads (or redraws) the window.
    fn palette_source(&self, cx: &App) -> PaletteSource {
        let now = code::now_ms();
        // The sessions, chats and Code together, newest first.
        let mut sessions: Vec<(i64, Row)> = Vec::new();
        for chat in self.chat_sessions.state(cx).list() {
            let at = chat.at_ms.unwrap_or(0);
            sessions.push((
                at,
                Row {
                    group: "Sessions".into(),
                    icon: Lucide::MessageSquare,
                    title: chat.title.clone().into(),
                    sub: None,
                    keys: chat.at_ms.map(|at| code::age(at, now).into()),
                    target: Target::Chat(chat.id.clone()),
                },
            ));
        }
        for project in &self.projects {
            for session in &project.sessions {
                sessions.push((
                    session.updated_at,
                    Row {
                        group: "Sessions".into(),
                        icon: Lucide::Code,
                        title: session.title.clone().into(),
                        sub: Some(project.name.clone().into()),
                        keys: Some(code::age(session.updated_at, now).into()),
                        target: Target::Code(session.id.clone()),
                    },
                ));
            }
        }
        sessions.sort_by_key(|row| std::cmp::Reverse(row.0));
        PaletteSource {
            sessions,
            session_rows: self.session_action_rows(cx),
            code_rows: self.code_action_rows(cx),
            new_project_rows: self.new_project_rows(cx),
            command_rows: self.project_command_rows(cx),
            new_in: self.new_in_rows(),
            pages: PAGES
                .iter()
                .filter(|entry| {
                    self.account_gateway().is_some()
                        || matches!(entry.go, Go::Page("settings/preferences") | Go::NewChat)
                })
                .copied()
                .collect(),
            inbox: self.inbox_state.unread,
            assistant: self.assistant_available(),
            online_preference: self.is_local() || self.online_preference_available(cx),
            visibility: self.settings_visibility(cx),
            searchable: self.account_gateway().is_some(),
        }
    }

    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_with("", window, cx);
    }

    /// Opens the palette with `query` already typed (a link, or find's "search all sessions").
    pub(super) fn open_palette_with(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.palette_source(cx);
        let open = PaletteOpen::new(source, window, cx);
        let entity = open.entity.clone();
        self.open_overlay(Overlay::Palette(open));
        if !query.is_empty() {
            entity.update(cx, |palette, cx| palette.set_query(query, window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_palette();
        self.focus_page(window, cx);
        cx.notify();
    }

    /// What the palette asked for.
    pub(super) fn on_palette_event(&mut self, event: PaletteEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PaletteEvent::Open(target) => self.palette_open_row(target, window, cx),
            PaletteEvent::Dismiss => self.close_palette(window, cx),
            PaletteEvent::Search { seq, query } => {
                if let Some(account) = self.account_gateway() {
                    account.search(seq, query);
                }
            }
            PaletteEvent::NeedOrgs => self.load_orgs(cx),
        }
    }

    /// Gateway's answer to a palette search: the palette takes it if it is the latest one.
    pub(super) fn palette_searched(
        &mut self,
        seq: u64,
        results: Result<Vec<SearchHit>, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = self.overlay.palette() {
            open.entity.update(cx, |palette, cx| palette.searched(seq, results, cx));
        }
    }

    /// Open a row and close the palette.
    fn palette_open_row(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        let before = window.focused(cx);
        self.dispatch(target, window, cx);
        // The page opened above is the one that takes the keys, not whatever was showing when the palette closed.
        // A target that focused a field of its own (Rename, a terminal) keeps it.
        if window.focused(cx) == before {
            self.focus_page(window, cx);
        }
    }

    /// Up, Down, Tab, Enter and Esc while the palette is open; whether the key was the palette's.
    pub(super) fn palette_key(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Esc closes at once, as it does for every overlay (`escape_overlay`), not on the next turn of the event loop.
        if key == "escape" && self.overlay.palette().is_some() {
            self.close_palette(window, cx);
            return true;
        }
        let Some(open) = self.overlay.palette() else {
            return false;
        };
        open.entity
            .update(cx, |palette, cx| palette.key(key, shift, window, cx))
    }

    /// The typed text the open palette would hand to the Assistant.
    pub(super) fn hand_off_text(&self, cx: &App) -> Option<String> {
        self.overlay.palette()?.entity.read(cx).hand_off_text()
    }
    /// The open session's menu actions (`session_menu.rs` for a Code session, `chat_menu.rs` for a chat).
    fn session_action_rows(&self, cx: &App) -> Vec<Row> {
        let row = |icon: Lucide, title: &str, action: SessionAction| Row {
            group: "This session".into(),
            icon,
            title: title.to_string().into(),
            sub: None,
            keys: None,
            target: Target::Session(action),
        };
        // A row the catalog has: its title, and the keys of the shortcut that runs it. The window's own flow runs it
        // (a cloud session ends with its machine; a delete asks in the menu), so the target stays the menu's.
        let app_row = |icon: Lucide, id: &'static str, action: SessionAction| Row {
            keys: app_keys(id).map(Into::into),
            ..row(icon, app_title(id), action)
        };
        match &self.view {
            View::Code(open) => {
                let Some(session) = self.session_by_id(&open.id) else {
                    return Vec::new();
                };
                let now = code::now_ms();
                let mut rows = vec![
                    Row {
                        keys: Some(if cfg!(target_os = "macos") { "⌘ F" } else { "Ctrl F" }.into()),
                        ..row(Lucide::Search, "Find in the session", SessionAction::Find)
                    },
                    app_row(Lucide::Pencil, "session.rename", SessionAction::Rename),
                ];
                if super::project_files::offered(session.machine.as_deref()) {
                    for (title, key, action) in [
                        ("Open a file", "secondary-p", SessionAction::OpenFile),
                        (
                            "Search the session's files",
                            "secondary-shift-f",
                            SessionAction::SearchFiles,
                        ),
                    ] {
                        rows.push(Row {
                            keys: Some(crate::shortcut_label::label(key).into()),
                            ..row(Lucide::Search, title, action)
                        });
                    }
                }
                if self.code_running() {
                    rows.insert(
                        0,
                        Row {
                            keys: Some(if cfg!(target_os = "macos") { "⌘ ." } else { "Ctrl ." }.into()),
                            ..row(Lucide::CircleStop, "Stop the agent's turn", SessionAction::Stop)
                        },
                    );
                }
                if !session.archived {
                    rows.push(if session.pinned {
                        row(Lucide::PinOff, "Unpin session", SessionAction::Pin(false))
                    } else {
                        app_row(Lucide::Pin, "session.pin", SessionAction::Pin(true))
                    });
                }
                rows.push(if session.archived {
                    app_row(Lucide::ArchiveRestore, "session.restore", SessionAction::Archive(false))
                } else {
                    app_row(Lucide::Archive, "session.archive", SessionAction::Archive(true))
                });
                if session.snoozed_until.is_some_and(|until| until > now) {
                    rows.push(row(Lucide::AlarmClockOff, "Unsnooze session", SessionAction::Unsnooze));
                }
                if !session.archived {
                    let local = chrono::Local::now();
                    for (label, at) in crate::snooze::presets(local) {
                        rows.push(Row {
                            sub: Some(crate::snooze::wake_text(at, local).into()),
                            ..row(Lucide::AlarmClock, &snooze_title(label), SessionAction::Snooze(at))
                        });
                    }
                }
                if session.settled && !session.archived {
                    rows.push(Row {
                        sub: Some("Back from Settled; a merge won't settle it again".into()),
                        ..row(Lucide::ListPlus, "Keep in list", SessionAction::KeepInList)
                    });
                }
                if let Some(branch) = session.branch.clone() {
                    rows.push(row(
                        Lucide::GitBranch,
                        "Copy branch name",
                        SessionAction::CopyBranch(branch),
                    ));
                }
                rows.push(app_row(Lucide::Trash, "session.delete", SessionAction::Delete));
                rows
            }
            // "This chat": Share, Find and Copy first, the three the default list shows.
            View::Chat if self.open_chat.head(cx).id().is_some() => {
                let chat_row = |icon: Lucide, title: &str, action: SessionAction, keys: Option<String>| Row {
                    group: "This chat".into(),
                    keys: keys.map(|keys| crate::shortcut_label::keys(&keys).join(" ").into()),
                    ..row(icon, title, action)
                };
                let mut rows = Vec::new();
                if !self.open_chat.entries(cx).is_empty() {
                    if self.chat_turns.asking.is_none() {
                        rows.push(chat_row(
                            Lucide::Share,
                            "Share chat",
                            SessionAction::Share,
                            Some(super::chat_menu::SHARE_KEYS.into()),
                        ));
                    }
                    rows.push(chat_row(
                        Lucide::Search,
                        "Find in this chat",
                        SessionAction::Find,
                        crate::key_bindings::keystroke("find-in-session"),
                    ));
                    rows.push(chat_row(
                        Lucide::Copy,
                        "Copy as Markdown",
                        SessionAction::CopyMarkdown,
                        None,
                    ));
                    rows.push(chat_row(
                        Lucide::Download,
                        "Download chat as .md",
                        SessionAction::Download,
                        None,
                    ));
                }
                let row = |icon: Lucide, title: &str, action: SessionAction| chat_row(icon, title, action, None);
                rows.push(row(Lucide::Pencil, "Rename chat", SessionAction::Rename));
                rows.push(if self.open_chat.head(cx).archived() {
                    row(
                        Lucide::ArchiveRestore,
                        "Restore chat from the archive",
                        SessionAction::Archive(false),
                    )
                } else {
                    row(Lucide::Archive, "Archive chat", SessionAction::Archive(true))
                });
                rows.push(row(Lucide::Trash, "Delete chat…", SessionAction::Delete));
                rows
            }
            _ => Vec::new(),
        }
    }

    /// New project, from any view, in both modes: the same dialog. Offline in Gateway mode it says why, and the dialog
    /// it opens keeps Create off. Local mode lists it once signed in, as the "+" menu does.
    pub(super) fn new_project_rows(&self, cx: &App) -> Vec<Row> {
        if !self.org_scope.projects_mode.read(cx).mode().gateway() && self.account_gateway().is_none() {
            return Vec::new();
        }
        let sub = if self.projects_offline(cx) {
            "You're offline. New projects wait until Nexus reconnects.".to_string()
        } else {
            format!("Repos and people, in {}", self.org_shown(cx))
        };
        vec![Row {
            group: "Commands".into(),
            icon: Lucide::FolderPlus,
            title: "New project".into(),
            sub: Some(sub.into()),
            keys: None,
            target: Target::NewProject,
        }]
    }

    /// The Code actions that are not the open session's: Pin project (the open session's, or the one New session
    /// picked), Add a project, and the slash commands' controls, as the Nexus app's palette has them.
    fn code_action_rows(&self, cx: &App) -> Vec<Row> {
        let code = matches!(self.view, View::Code(_) | View::NewCode);
        if !code {
            return Vec::new();
        }
        let row = |icon: Lucide, title: String, sub: Option<SharedString>, target: Target| Row {
            group: "Actions".into(),
            icon,
            title: title.into(),
            sub,
            keys: None,
            target,
        };
        let mut rows = Vec::new();
        if matches!(self.view, View::NewCode) {
            rows.push(row(
                Lucide::Link2,
                "Copy prompt link".into(),
                Some("Opens this draft in Nexus for desktop".into()),
                Target::CopyPromptLink,
            ));
        }
        let project_id = match &self.view {
            View::Code(open) => self.session_by_id(&open.id).map(|session| session.project_id.clone()),
            _ => self.code_form.project.clone(),
        };
        // A server's project is pinned there, as the sidebar's menu does it; this computer's needs the runner.
        if let Some(project) = project_id
            .and_then(|id| self.projects.iter().find(|project| project.id == id))
            .filter(|project| project.machine.is_some() || self.runner.is_some())
        {
            let (icon, title) = if project.pinned {
                (Lucide::PinOff, "Unpin project")
            } else {
                (Lucide::Pin, app_title("project.pin"))
            };
            rows.push(row(
                icon,
                title.into(),
                Some(project.name.clone().into()),
                Target::PinProject(project.id.clone(), !project.pinned),
            ));
        }
        rows.push(row(
            Lucide::FolderPlus,
            "Add a project".into(),
            None,
            Target::AddProject,
        ));
        // A session on this computer edits its project's commands from here (the Nexus app's "Edit project commands").
        if let View::Code(open) = &self.view
            && let Some(session) = self.session_by_id(&open.id)
            && Self::commands_unavailable(&open.id).is_none()
        {
            let title = if crate::project_commands::of(&session.project_id, cx).is_empty() {
                "Add a project command"
            } else {
                "Edit project commands"
            };
            rows.push(row(
                Lucide::Play,
                title.into(),
                Some("Commands like npm run dev, each with a button and a key".into()),
                Target::EditCommands,
            ));
        }
        for (action, name, hint) in slash::palette_commands() {
            rows.push(row(
                Lucide::ArrowUpDown,
                format!("/{name}"),
                Some(hint.into()),
                Target::Slash(action),
            ));
        }
        rows
    }

    /// The open Code session's project commands as "Run <name>" rows, with the command's first line and its key, while
    /// the session can run them (the Nexus app's palette group "Project commands").
    fn project_command_rows(&self, cx: &App) -> Vec<Row> {
        let View::Code(open) = &self.view else {
            return Vec::new();
        };
        let Some(session) = self.session_by_id(&open.id) else {
            return Vec::new();
        };
        if Self::commands_unavailable(&open.id).is_some() {
            return Vec::new();
        }
        let mac = cfg!(target_os = "macos");
        crate::project_commands::of(&session.project_id, cx)
            .into_iter()
            .map(|script| Row {
                group: "Project commands".into(),
                icon: Lucide::Play,
                title: format!("Run {}", script.name).into(),
                sub: Some(scripts::first_line(&script.command).to_string().into()),
                keys: crate::project_commands::key_caps(script.shortcut.as_deref(), mac).map(Into::into),
                target: Target::RunCommand(open.id.clone(), script),
            })
            .collect()
    }

    /// "New session in <project>" for each project, pinned first (the Nexus app's `pickerProjects`).
    fn new_in_rows(&self) -> Vec<Row> {
        let (pinned, rest): (Vec<_>, Vec<_>) = self.projects.iter().partition(|project| project.pinned);
        pinned
            .into_iter()
            .chain(rest)
            .map(|project| Row {
                group: "New session".into(),
                icon: Lucide::SquarePen,
                title: format!("New session in {}", project.name).into(),
                sub: None,
                keys: None,
                target: Target::NewIn(project.id.clone()),
            })
            .collect()
    }

    /// Hand the keyboard to the page now showing. The palette's own field is gone with it, and a page without
    /// a field (Usage, Inbox, Settings) would leave focus on nothing, so Ctrl+K would stay dead until a click.
    pub(super) fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        match focus_for(&self.view) {
            PageFocus::Composer => self.focus_composer(window, cx),
            PageFocus::Workspace => window.focus(&self.focus, cx),
            PageFocus::Own => match self.view {
                View::Library => self.library.search.update(cx, |state, cx| state.focus(window, cx)),
                View::Models => self.models_page.search.update(cx, |state, cx| state.focus(window, cx)),
                _ => {}
            },
        }
    }
}

/// The shortcuts the app really binds (`key_bindings` in `main.rs`, with the keys the person set in Settings ›
/// Keyboard shortcuts), plus the palette's own keys. A shortcut the person cleared is left out.
pub(super) fn shortcut_rows() -> Vec<Row> {
    let mac = cfg!(target_os = "macos");
    let label = |action: &str| match action.rsplit("::").next().unwrap_or(action) {
        "Quit" => Some("Quit"),
        "NewChat" => Some("New session"),
        "ToggleSidebar" => Some("Toggle sidebar"),
        "OpenAssistant" => Some("Open Nexus"),
        "AskAboutNexus" => Some("Ask about Nexus"),
        "NewConversation" => Some("New conversation with Nexus"),
        "FindChat" => Some("Search"),
        "FindInChat" => Some("Find in the session"),
        "StashPrompt" => Some("Stash the draft (empty message box: bring a stashed one back)"),
        "ToggleSidePane" => Some("Toggle workbench"),
        "ToggleTerminal" => Some("Toggle terminal"),
        "NewTerminal" => Some("New terminal"),
        "MaximizeTerminal" => Some("Maximize terminal"),
        "ResetLayout" => Some("Reset layout"),
        "ToggleMaximizeWorkbench" => Some("Expand workbench"),
        "SideTool1" => Some("Workbench: Changes"),
        "SideTool2" => Some("Workbench: Files"),
        "SideTool3" => Some("Workbench: Browser"),
        "SideTool4" => Some("Workbench: Terminal"),
        "SideTool5" => Some("Workbench: Artifacts"),
        "SideTool6" => Some("Workbench: Overview"),
        "SideTool7" => Some("Workbench: Side chat"),
        // Code's session keys (`session_keys.rs`), with the Nexus app's labels. Mod+1 to Mod+9 fold into one row.
        "JumpSession1" => Some("Jump to the 1st to 9th session in the sidebar"),
        "AddProject" => Some("Add a project (a folder)"),
        "PreviousSession" => Some("Previous session"),
        "NextSession" => Some("Next session"),
        "FocusComposer" => Some("Focus the message box"),
        "ToggleChanges" => Some("Show or hide Changes"),
        "PickModel" => Some("Pick the model"),
        "OpenInbox" => Some("Open the Inbox"),
        "OpenArtifacts" => Some("Open Artifacts"),
        "StopTurn" => Some("Stop the agent's turn"),
        "CycleModel" => Some("Next model"),
        "CycleEffort" => Some("Next effort level"),
        "CycleMode" => Some("Next permission mode (Full access only from its menu)"),
        "AccountMenu" => Some("Pick the plan account new sessions start on"),
        "NextAccount" => Some("Next plan account"),
        "ArchiveSession" => Some("Archive or restore the session"),
        "SnoozeSession" => Some("Snooze the session (a snoozed one wakes)"),
        "CopyBranch" => Some("Copy the branch name"),
        "RenameSession" => Some("Rename the session"),
        "DeleteSession" => Some("Delete the session"),
        _ => None,
    };
    let keys = |binding: &gpui_kit::KeyBinding| {
        binding
            .keystrokes()
            .iter()
            .map(|stroke| {
                let stroke = stroke.inner();
                let m = &stroke.modifiers;
                let mut parts: Vec<String> = Vec::new();
                if m.control {
                    parts.push(if mac { "⌃" } else { "Ctrl" }.into());
                }
                if m.alt {
                    parts.push(if mac { "⌥" } else { "Alt" }.into());
                }
                if m.shift {
                    parts.push(if mac { "⇧" } else { "Shift" }.into());
                }
                if m.platform {
                    parts.push(if mac { "⌘" } else { "Super" }.into());
                }
                parts.push(match stroke.key.as_str() {
                    "enter" => "Enter".into(),
                    "backspace" => if mac { "⌫" } else { "Backspace" }.into(),
                    key => key.to_uppercase(),
                });
                parts.join(" ")
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let icon = |title: &str| match title {
        "Quit" => Lucide::LogOut,
        "New session" => Lucide::SquarePen,
        "Toggle sidebar" => Lucide::PanelLeft,
        "Search" => Lucide::Search,
        "Stash the draft (empty message box: bring a stashed one back)" => Lucide::Bookmark,
        "Toggle workbench" => Lucide::PanelRight,
        "Expand workbench" => Lucide::Maximize2,
        "Workbench: Changes" => Lucide::FileDiff,
        "Workbench: Files" => Lucide::Files,
        "Workbench: Browser" => Lucide::Globe,
        "Workbench: Artifacts" => Lucide::FileText,
        "Previous session" | "Next session" | "Jump to the 1st to 9th session in the sidebar" => Lucide::ArrowUpDown,
        "Add a project (a folder)" => Lucide::FolderPlus,
        "Open the Inbox" => Lucide::Inbox,
        "Open Artifacts" => Lucide::Share2,
        "Stop the agent's turn" => Lucide::CircleStop,
        "Archive or restore the session" => Lucide::Archive,
        "Snooze the session (a snoozed one wakes)" => Lucide::AlarmClock,
        "Copy the branch name" => Lucide::GitBranch,
        "Rename the session" => Lucide::Pencil,
        "Delete the session" => Lucide::Trash,
        "Move" => Lucide::ArrowUpDown,
        "Next group" => Lucide::ChevronsRight,
        "Open" => Lucide::CornerDownLeft,
        "Close" => Lucide::X,
        _ => Lucide::SquareTerminal,
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut add = |group: &str, title: &str, keys: String| {
        rows.push(Row {
            group: group.to_string().into(),
            icon: icon(title),
            title: title.to_string().into(),
            sub: None,
            keys: Some(keys.into()),
            target: Target::Info,
        });
    };
    let mut seen: Vec<&'static str> = Vec::new();
    let mut found: Vec<(&'static str, String)> = Vec::new();
    for binding in crate::key_bindings() {
        let Some(title) = label(binding.action().name()) else {
            continue;
        };
        // A text box's copy of a key (`Workspace > Input`) is the same row.
        let keys = if title.starts_with("Jump to the 1st") {
            if mac { "⌘ 1–9" } else { "Ctrl 1–9" }.to_string()
        } else {
            keys(&binding)
        };
        // A second binding for the same action (Ctrl Shift ` and Ctrl ~) is one row.
        if !seen.contains(&title) {
            seen.push(title);
            found.push((title, keys));
        }
    }
    // Most used first; Quit last, so nothing destructive sits at the top of the sheet.
    found.sort_by_key(|(title, _)| *title == "Quit");
    for (title, keys) in found {
        add("Keyboard shortcuts", title, keys);
    }
    add(
        "In a Code session",
        "Find a file",
        crate::shortcut_label::label("secondary-p"),
    );
    add(
        "In a Code session",
        "Search project files",
        crate::shortcut_label::label("secondary-shift-f"),
    );
    add("In the palette", "Move", "↑ ↓".into());
    add("In the palette", "Next group", "Tab".into());
    add("In the palette", "Open", "Enter".into());
    add("In the palette", "Close", "Esc".into());
    rows
}

/// The Assistant's own settings, each a native view (A24·e: ⌘K matches settings too, "Nexus › Approvals").
const ASSISTANT_SETTINGS: &[(&str, &str, PageId)] = &[
    (
        "Approvals",
        "assistant nexus asks first ask before always allow spend limit rules revoke autonomy",
        PageId::AgentApprovals,
    ),
    (
        "Privacy",
        "assistant nexus pause resume stop revoke all access disconnect what it can see trust",
        PageId::AgentPrivacy,
    ),
    (
        "Passwords and payments",
        "assistant nexus vault passwords cards payment logins autofill",
        PageId::AgentVault,
    ),
    (
        "Memory",
        "assistant nexus what nexus knows notes remember forget learning about me",
        PageId::AgentMemory,
    ),
    (
        "Discover",
        "assistant nexus suggestions ideas things to try skills",
        PageId::AgentDiscover,
    ),
];

/// The Assistant's settings the query names, as Settings rows, with the best score. Nothing for an empty query.
pub(super) fn assistant_setting_rows(query: &str) -> (f32, Vec<Row>) {
    if query.is_empty() {
        return (0., Vec::new());
    }
    let mut found: Vec<(f32, Row)> = ASSISTANT_SETTINGS
        .iter()
        .filter_map(|(name, keywords, view)| {
            let title = format!("Nexus › {name}");
            let best = score(name, query)
                .into_iter()
                .chain(score(&title, query))
                .chain(score(keywords, query).map(|value| value * 0.7))
                .fold(None, |best: Option<f32>, value| {
                    Some(best.map_or(value, |best| best.max(value)))
                })?;
            Some((
                // With the settings' rows (0.8 and under), above them for a name that matches.
                best.min(0.85),
                Row {
                    group: "Settings".into(),
                    icon: Lucide::Settings,
                    title: title.into(),
                    sub: None,
                    keys: None,
                    target: Target::AssistantView(*view),
                },
            ))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    (
        found.first().map_or(0., |(best, _)| *best),
        found.into_iter().map(|(_, row)| row).collect(),
    )
}

/// Every setting the query names, best first, as rows (`settingsItems`): the setting's name over its group and page.
/// Only what this account may open is listed (`Visibility`).
pub(super) fn settings_rows(query: &str, visibility: &super::settings_registry::Visibility) -> Vec<Row> {
    super::settings_search::search(query, visibility)
        .into_iter()
        .take(PER_GROUP)
        .map(|hit| {
            let locked = visibility.signed_out && hit.requires_sign_in();
            // An Assistant view is a place inside Settings, not a field to scroll to.
            let anchor = hit
                .anchor
                .filter(|_| hit.dest != super::settings_registry::Dest::Assistant);
            let target = match hit.section {
                Some(section) => {
                    anchor.map_or(Target::Setting(section), |anchor| Target::SettingField(section, anchor))
                }
                None if locked => {
                    let section = super::SettingsSection::GatewayLink(hit.dest);
                    hit.anchor
                        .map_or(Target::Setting(section), |anchor| Target::SettingField(section, anchor))
                }
                None => Target::SettingOnWeb(format!(
                    "{}{}",
                    hit.dest.web_path(),
                    hit.anchor.map(|anchor| format!("#{anchor}")).unwrap_or_default()
                )),
            };
            Row {
                group: "Settings".into(),
                icon: if locked {
                    Lucide::Lock
                } else if hit.section.is_some() {
                    Lucide::Settings
                } else {
                    Lucide::ExternalLink
                },
                title: hit.label.into(),
                sub: if locked {
                    Some(crate::pages::ui::REQUIRES_SIGN_IN.into())
                } else {
                    (hit.breadcrumb.len() > 1).then(|| hit.breadcrumb[..hit.breadcrumb.len() - 1].join(" › ").into())
                },
                keys: None,
                target,
            }
        })
        .collect()
}

pub(super) fn hit_row(hit: &SearchHit) -> Row {
    let icon = match hit.entity.as_str() {
        "session" => Lucide::MessageSquare,
        "artifact" => Lucide::Share2,
        "member" | "invitation" => Lucide::Users,
        "team" => Lucide::UsersRound,
        "model" | "policy" => Lucide::Cpu,
        _ => Lucide::ArrowUpRight,
    };
    Row {
        group: if hit.entity == "session" {
            "Sessions".into()
        } else {
            hit.group.clone().into()
        },
        icon,
        title: hit.title.clone().into(),
        sub: hit.subtitle.clone().map(Into::into),
        keys: None,
        target: Target::Hit(Box::new(hit.clone())),
    }
}

/// A row's keys, one filled cap per key (`.nx-palette-keycaps`).
pub(super) fn keycaps(keys: &str, selected: bool, palette: Palette) -> impl IntoElement {
    h_flex().flex_none().gap(px(4.)).children(keys.split(' ').map(|key| {
        div()
            .min_w(px(20.))
            .h(px(20.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(if selected { palette.selected } else { palette.hover })
            .text_size(px(11.))
            .text_color(palette.muted)
            .child(key.to_string())
    }))
}

/// A row's keys or age as plain faint text: "Ctrl Shift S", "4m". No box per key.
pub(super) fn key_text(text: SharedString, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(palette.faint)
        .child(text)
}

/// A footer hint: the key in faint text, then what it does, 6 apart.
pub(super) fn hint(key: &'static str, label: &'static str, palette: Palette) -> impl IntoElement {
    h_flex()
        .gap(px(6.))
        .child(div().text_color(palette.faint).child(key))
        .child(label)
}

/// Whether an entry opens in the system browser (a Nexus UI page this build doesn't draw), so its row ends with ↗.
pub(super) fn opens_web(go: Go) -> bool {
    match go {
        Go::Page("models" | "settings/preferences" | "settings/api-keys" | "library" | "notifications" | "docs") => {
            false
        }
        Go::Page(path) => {
            let page = path.split('/').next().filter(|first| *first == "usage").unwrap_or(path);
            crate::pages::PageId::from_web_path(page).is_none()
        }
        _ => false,
    }
}

/// Where the keyboard goes when the palette closes.
#[derive(Debug, PartialEq)]
enum PageFocus {
    /// The message field of a chat or Code session.
    Composer,
    /// The workspace itself: the page has no field, but shortcuts like Ctrl+K must still reach it.
    Workspace,
    /// The page has its own search field (Library, Models). It takes the keyboard when the page opens, and
    /// again when the palette closes over a page that is already open, since opening the palette moved focus away.
    Own,
}

fn focus_for(view: &View) -> PageFocus {
    match view {
        View::Chat | View::Code(_) | View::NewCode => PageFocus::Composer,
        View::Library | View::Models => PageFocus::Own,
        View::Inbox
        | View::TeamSessions
        | View::Docs
        | View::Issues
        | View::Settings(_)
        | View::Page(_)
        | View::Bot(_)
        | View::Pull(_)
        | View::Resources(_) => PageFocus::Workspace,
    }
}

#[cfg(test)]
mod tests;

/// The open palette, as the tests drive it: type into it and read its rows.
#[cfg(test)]
impl Workspace {
    pub(super) fn palette_typed(&mut self, query: String, cx: &mut Context<Self>) {
        let open = self.overlay.palette().expect("the palette is open");
        open.entity.update(cx, |palette, cx| palette.typed(query, cx));
    }

    pub(super) fn palette_rows(&self, cx: &App) -> Vec<Row> {
        let open = self.overlay.palette().expect("the palette is open");
        open.entity.read(cx).rows().to_vec()
    }
}
