//! The main window: the sessions on the left, the open chat on the right, the composer under it. Signed out, the
//! window shows the device sign-in instead.
//!
//! The parts draw in their own files: [`sidebar`], [`transcript`] (the messages), [`composer`] (the prompt box
//! and its model menu) and [`code_view`] (a Code session). This file holds the state they share and what changes it.

mod account_chip;
mod account_names;
mod account_states;
mod agent_settings;
mod agent_setup;
mod agents_tool;
use nexus_desktop_composer::answer_footer;
mod answer_links;
mod api_keys_view;
mod approval_keys;
mod archive;
mod artifact_picker;
mod assistant;
mod assistant_conversations;
mod assistant_title;
mod backdrop;
mod backdrop_live;
mod blocked_models;
mod bot_pay;
mod bulk_delete;
mod chat_attachments;
mod chat_choices;
mod chat_column;
mod chat_menu;
mod chat_queue;
mod chat_rewind;
mod chat_rows;
mod chat_sessions;
mod chat_share;
mod chat_skills;
mod cite_selection;
mod claude_trust;
mod clone_form;
mod clones;
mod cloud_accounts;
mod cloud_asleep;
mod cloud_codex;
mod cloud_default;
#[cfg(test)]
#[path = "cloud_default_view_tests.rs"]
mod cloud_default_view_tests;
mod cloud_ending;
mod cloud_memory;
mod cloud_plan_login;
mod cloud_questions;
mod cloud_ready;
mod cloud_row_state;
mod cloud_saved;
#[cfg(test)]
#[path = "cloud_stale_tests.rs"]
mod cloud_stale_tests;
mod cloud_start_account;
mod cloud_starts;
mod cloud_view;
pub(crate) use crate::ui::code_block;
mod code_dock;
mod code_find;
mod code_folds;
mod code_jump;
mod code_list;
mod code_media;
mod code_nav;
mod code_pages;
mod code_recovery;
mod code_scrollback;
pub(crate) use crate::setup::compaction;
mod agent_project_create;
#[cfg(test)]
mod agent_project_create_tests;
mod controlled_from;
mod diff_fold;
mod gateway_chat;
mod gateway_groups;
mod gateway_pick;
#[cfg(test)]
#[path = "gateway_pick_tests.rs"]
mod gateway_pick_tests;
mod gateway_project_delete;
mod gauge;
mod gauge_look;
use nexus_desktop_sidebar::gateway_rows;
mod ide;
mod kept_chats;
pub(crate) mod key_bindings;
mod launch_motion;
mod leftover_row;
mod live_chat;
#[cfg(test)]
mod local_mode_tests;
mod missing_dialog;
mod missing_view;
mod new_project;
pub(crate) use agent_project_create::Reply as AgentReply;
mod new_project_clone;
#[cfg(test)]
mod new_project_clone_tests;
mod new_project_clone_view;
mod new_project_people;
mod new_project_people_view;
#[cfg(test)]
mod new_project_tests;
mod new_project_view;
#[cfg(test)]
mod passing_note_tests;
mod permission_queue;
mod plan_host;
mod plan_probe;
#[cfg(test)]
mod plan_probe_tests;
pub(crate) mod project_commands;
mod project_dialog;
mod project_drag;
pub(crate) use nexus_desktop_sidebar::project_groups;
mod project_import_run;
#[cfg(test)]
mod project_import_tests;
mod project_import_view;
mod project_page;
#[cfg(test)]
mod project_page_tests;
mod project_ui;
mod projects_mode;
mod rename_form;
mod render_sync;
mod returns;
mod setup_fix;
mod share_ui;
mod warm_chat;
/// Build the new session's background before the first window (`backdrop.rs`).
pub(crate) use backdrop::prewarm as prewarm_backdrop;
pub(crate) use code_dock::MenuTrigger;
pub(crate) use code_dock::menu_item_hover;
pub(crate) use found_mark_setting::start as start_found_mark;
pub(crate) use show_replies::start as start_show_replies;
mod auto_preview;
mod auto_route_preview;
pub(crate) mod browser_detach;
mod cloud_outgoing;
mod code_session;
#[cfg(test)]
mod code_start_tests;
mod code_stop;
mod code_title;
mod code_view;
pub(crate) mod commands_detach;
mod compare_card;
mod composer;
mod composer_indent;
#[cfg(test)]
mod queue_actions_tests;
pub(crate) use crate::ui::composer_marks;
pub(crate) use nexus_desktop_composer::strip as composer_strip;
#[cfg(test)]
mod composer_strip_layout_tests;
#[cfg(test)]
mod composer_switch_tests;
#[cfg(test)]
mod composer_view_tests;
mod crash_prompt;
mod crew_line;
mod cross_project;
mod diff_comments;
mod drafts;
pub(crate) mod files_detach;
#[cfg(test)]
mod frame_cost_tests;
#[cfg(test)]
mod model_picker_cost_tests;
mod send_now;
/// Write every window's composer drafts now (`drafts.rs`): the app is quitting.
pub(crate) use cloud_saved::SavedStarts;
pub(crate) use drafts::flush as flush_composer_drafts;
mod agent_switch;
mod base_pick;
use crate::models::attached_files;
pub(crate) use crate::models::code_picker;
mod channels;
mod docs_view;
mod feedback_dialog;
#[cfg(test)]
mod file_card_tests;
use crate::side::file_chips;
mod file_open;
mod file_picker;
pub(crate) mod find_bar;
pub(crate) mod find_query;
mod find_reveal;
mod floating_dock;
use crate::ui::folder_motion;
mod foot_fade;
mod fork_points;
#[cfg(test)]
mod fork_tests;
pub(crate) mod gateway_access;
pub(crate) use crate::ui::glass;
mod harness;
mod image_viewer;
mod inbox_marks;
mod inbox_view;
mod interrupt_bars;
mod issues_connect;
mod issues_view;
mod language_picker;
mod last_place;
mod library_view;
mod limit_line;
mod link_menu;
mod machine_detach;
use crate::ui::logo;
mod machine_retry;
use nexus_desktop_sessions::machine_source;
mod measure_send;
pub(crate) use crate::ui::message_text;
use nexus_desktop_composer::message_actions;
use nexus_desktop_composer::message_editor;
use nexus_desktop_composer::message_versions;
use nexus_desktop_new_session::menu_side;
mod mic;
mod mic_actions;
use crate::voice::mic_view;
mod minimap;
mod missing_agents;
mod model_menu;
mod models_providers;
mod models_view;
mod move_worktree;
mod navigation;
mod new_code;
mod nexus_budget;
pub(crate) mod nexus_sign_in;
mod no_key;
#[cfg(test)]
mod notify_allow_tests;
use nexus_desktop_composer::sent_files;
#[cfg(test)]
mod agent_window_tests;
mod session_picker;
use nexus_desktop_composer::artifact_chip_menu;
mod artifact_list;
mod artifact_media;
mod artifact_slots;
#[cfg(test)]
mod artifact_slots_tests;
mod artifact_switcher;
mod dispatch;
#[cfg(test)]
mod dispatch_tests;
pub(crate) mod folder_setup_run;
mod notice_host;
mod open_chat;
mod opencode_rows;
mod org_menu;
mod org_scope;
#[cfg(test)]
mod org_scope_tests;
mod outside_prompt;
mod overlay;
mod page_canvas;
mod page_card;
mod page_card_menu;
mod page_comment_anchors;
mod page_comment_answers;
mod page_comment_card;
mod page_comment_composer;
mod page_comment_nexus;
mod page_comment_rules;
mod page_comments;
mod page_header;
mod page_loading;
mod page_opening;
mod page_panel;
mod page_share;
mod page_share_access;
mod page_share_view;
mod palette_view;
mod pane;
mod pane_motion;
mod panel_view;
mod pay_bar;
mod pending_sends;
mod person_subsession;
mod picker_navigation;
mod place_links;
mod plans_off;
mod project_clone_here;
mod project_clone_here_chip;
mod project_clone_here_folder;
mod project_clone_here_setup;
#[cfg(test)]
mod project_clone_here_tests;
mod project_delete;
mod project_files;
use nexus_desktop_sidebar::project_list;
mod project_match;
mod project_memory_menu;
mod project_menu;
mod project_menu_github;
mod project_settings_here;
mod project_trust_menu;
mod project_trust_row;
mod prompt_history;
mod pull_card;
mod pull_hover;
mod pull_stack;
mod pull_view;
mod read_only;
mod resources_host;
mod trust_notice_row;
use nexus_desktop_sessions::repo_groups;
mod review_pick;
use crate::ui::row_exit;
#[cfg(test)]
mod browser_origin_tests;
mod first_connection;
mod handoff_card;
mod held_send;
mod pull_rollup;
mod run_place;
mod runs;
mod search;
mod secret_card;
mod seen;
mod send_back;
mod server_folder;
mod session_export;
pub(crate) mod session_keys;
mod session_menu;
mod session_menu_offer;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use first_connection::tests as first_connection_tests;
#[cfg(test)]
mod live_fields_tests;
mod local_mode;
mod offline_strip;
mod onboarding;
mod queue_drag;
use nexus_desktop_sessions::queue_hold;
mod action_card;
mod card_input;
mod chat_voice;
mod device_notice;
mod queued_edit;
mod restart_prompt;
mod revoked_notice;
use nexus_desktop_sidebar::section_pick;
mod session_drag;
mod session_drag_edge;
use nexus_desktop_sidebar::session_drop;
mod session_drop_undo;
mod session_message;
mod session_message_body;
mod session_result_body;
// Other sessions' messages in the transcript: their rules (`inbox_rows.rs`) and the senders' logo stack.
#[cfg(test)]
mod agent_inbox_tests;
mod disc_stack;
mod inbox_rows;
mod session_accounts;
use nexus_desktop_sidebar::session_order;
mod session_peek;
mod session_peek_background;
mod session_peek_pull;
mod session_peek_wake;
use nexus_desktop_sidebar::session_sections;
mod session_share;
mod session_snooze_drops;
mod session_start;
use nexus_desktop_sidebar::session_tree;
mod session_voice;
use nexus_desktop_sidebar::sessions_list;
mod found_mark_setting;
mod settings_access;
mod settings_assistant;
mod settings_registry;
mod settings_results;
mod settings_search;
mod settings_shell;
mod settings_view;
mod setup_row;
mod shortcuts_page;
mod show_replies;
mod side_chat;
mod side_chat_status;
mod side_pane;
mod sidebar;
mod sidebar_awake;
mod sidebar_bot_menu;
mod sidebar_bots;
mod sidebar_edge_cue;
mod sidebar_filter;
mod sidebar_folds;
mod sidebar_groups;
mod sidebar_history;
mod sidebar_hold;
mod sidebar_host;
mod sidebar_machines;
// The sidebar's session marks (`crates/nexus-desktop-composer/src/status_marks.rs`), at their old path.
use nexus_desktop_composer::status_marks as sidebar_marks;
mod sidebar_resize;
mod sidebar_sections;
mod sidebar_select;
mod sign_in;
mod sign_in_parts;
mod sign_in_view;
mod slash;
mod stacked_replies;
mod start_blockers;
mod start_hints;
mod start_readiness;
mod started_from;
mod startup;
mod stash;
mod subsession_card;
mod subsession_merge;
mod subsession_view;
mod team_following;
mod team_presence;
mod team_sessions;
mod text_paste;
mod theme_layout;
mod title_bar;
use crate::ui::title_fade;
mod remote_control_prompt;
mod tool_body;
mod transcript;
mod update_restart;
mod update_toast;
mod uploads;
mod usage;
mod usage_meter;
mod usage_prompt;
mod usage_warning;
mod watched_row;
mod web_sources;
pub(crate) use crate::ui::where_fit;
mod working_times;
mod write_it;

use crate::workspace::gateway_access::AccountApp;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::ui::tooltip::Tip as _;
use futures::channel::mpsc::UnboundedReceiver;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Theme, ThemeMode, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::backend::Backend;
use crate::code::{CodeProject, CodeStore};
use crate::code_run::{CodeEvent, CodeRunner};
use crate::gateway::Event;
use crate::model::{ModelChoice, SessionSummary};
use crate::owner::Owner;
use crate::palette::{Palette, ThemeChoice};
use code_view::CodeView;
use mic::MicState;
use settings_view::SettingsSection;
use transcript::Entry;

actions!(workspace, [NewChat, ToggleSidebar, FindChat, FindInChat]);
// The next and the previous match, find reopened with its last query when closed (F3, Shift+F3, Mod+G, Mod+Shift+G).
actions!(workspace, [FindNext, FindPrevious]);
// Back and forward in the window's history (`ui/src/actions.rs`).
pub(crate) use crate::ui::actions::{GoBack, GoForward};
// Settings › Preferences from anywhere in the window: Ctrl+, (⌘, on macOS).
actions!(workspace, [OpenSettings]);
// The Assistant from anywhere in the window (Cmd+J, or Ctrl+J), as its sidebar row's hint shows.
actions!(workspace, [OpenAssistant, AskAboutNexus]);
// A new conversation with Nexus from anywhere in the window (Cmd+Shift+J, or Ctrl+Shift+J).
actions!(workspace, [NewConversation]);
// ⌃⌘O: the account switcher.
actions!(workspace, [SwitchAccount]);
pub use page_panel::TogglePageCommentMode;
pub use side_pane::{
    MaximizeTerminal, NewTerminal, ResetLayout, SideTool1, SideTool2, SideTool3, SideTool4, SideTool5, SideTool6,
    SideTool7, ToggleChatBrowser, ToggleMaximizeWorkbench, ToggleSidePane, ToggleTerminal,
};
pub use stash::StashPrompt;

/// How often the Code sessions are read again from the Nexus app's store.
const CODE_POLL: Duration = Duration::from_secs(2);
/// With the store watched: the timer that only catches a missed event, and how long a burst of writes settles.
const CODE_NET: Duration = Duration::from_secs(30);
const CODE_SETTLE: Duration = Duration::from_millis(150);
/// How often the unread count is read again, and the Inbox's list while it is open.
const INBOX_COUNT_POLL: Duration = Duration::from_secs(60);
const INBOX_LIST_POLL: Duration = Duration::from_secs(8);
/// The interface font (`tokens::UI_FONT`).
const FONT: &str = crate::tokens::UI_FONT;
use nexus_desktop_composer::PLACEHOLDER;
const FIND_HINT: &str = if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl K" };
/// How long the copy button shows its check.
const COPIED_FOR: Duration = Duration::from_millis(1400);

/// A place in the back and forward history.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// A Gateway chat, or a new one (`None`).
    Chat(Option<SessionSummary>),
    Code(String),
    /// The form for a new Code session.
    NewCode,
    /// The Artifacts library.
    Library,
    Inbox,
    /// A docs page, by its path under `/docs`.
    Docs(String),
    /// The person's Linear issues.
    Issues,
    Settings(SettingsSection),
    SettingsField(SettingsSection, &'static str),
    Models,
    /// A page drawn by `pages/`: a place of its own (Overview, Usage).
    Page(crate::pages::PageId),
    /// A Code session's pull request page, by the session's id.
    Pull(String),
    /// What sessions hold on this computer (More › Resources).
    Resources,
}

/// Resources retained from the primary window; no Workspace or window-bound entities.
pub(crate) struct RetainedPrimary {
    pub(crate) identity: crate::windows::retention::Identity,
    navigation: navigation::Retained,
    new_code: Option<RetainedNewCode>,
    terminals: side_pane::RetainedPrivateTerminals,
    execution: Option<gateway_chat::Retained>,
}

impl RetainedPrimary {
    pub(crate) fn browser_copy(&self, key: &browser_detach::Key) -> bool {
        if self.identity != key.identity {
            return false;
        }
        let runs::Source::Local { data, scope } = &key.source else {
            return false;
        };
        self.terminals.has_browser_origin(
            &key.session,
            &crate::side::browser::agent::LocalOrigin {
                data: data.clone(),
                scope: scope.clone(),
                machine: None,
            },
        )
    }

    pub(crate) fn discard_stale_browsers(&mut self) {
        self.terminals.discard_stale_browsers();
    }

    pub(crate) fn browser_output_conflict(&self, key: &browser_detach::Key) -> bool {
        self.identity == key.identity && self.terminals.browser_output_conflict(key)
    }
    pub(crate) fn has_browser_origin(&self, thread: &str, origin: &crate::side::browser::agent::LocalOrigin) -> bool {
        self.terminals.has_browser_origin(thread, origin)
    }
}

struct RetainedNewCode {
    project: Option<String>,
    source: Option<runs::Source>,
    plain: bool,
    cloud: bool,
}

/// What the main area shows.
enum View {
    /// A Gateway chat: the open one (`current`), or a new one.
    Chat,
    /// A Code session of this computer, read from the Nexus app's store.
    Code(CodeView),
    /// A new Code session: its project, agent, model and permissions, then the first message (`new_code.rs`).
    NewCode,
    /// The Artifacts library: what was shared with the person, by them, and their pages.
    Library,
    /// The Inbox: notifications and the Code sessions that need the person.
    Inbox,
    /// Read-only team-visible Code sessions, through the shared session-sync reader.
    TeamSessions,
    /// Nexus UI's docs.
    Docs,
    /// The person's Linear issues, to triage one into a session (`issues_view.rs`).
    Issues,
    /// Settings, at one section.
    Settings(SettingsSection),
    /// The Models catalog.
    Models,
    /// A place drawn by `pages/` (Overview, Usage).
    Page(crate::pages::PageId),
    /// A Code session's pull request page (`pull_view.rs`).
    Pull(Entity<crate::pages::pull_request::PullRequestPage>),
    /// What sessions hold on this computer (`nexus-desktop-resources`). It owns its sampler: leaving it stops sampling.
    Resources(Entity<nexus_desktop_resources::page::ResourcesPage>),
    /// A bot's page, from its sidebar row (`NEXUS_UI_BOTS`).
    Bot(Entity<crate::pages::bots::BotPage>),
}

/// The same resolver used by settings navigation also determines account links' action labels.
pub(crate) fn settings_path_is_native(path: &str) -> bool {
    settings_registry::resolve(path).is_some()
}

#[derive(Clone)]
pub(super) enum Auth {
    /// The saved sign-in is not read yet (a slow keychain at startup, or another Gateway): the startup shell
    /// (`startup.rs`), never the sign-in card.
    Restoring,
    /// A sign-in the person started is being checked: the sign-in card, busy.
    Checking,
    SignedOut {
        error: Option<SharedString>,
    },
    Waiting {
        user_code: SharedString,
        link: SharedString,
        deadline: std::time::Instant,
    },
    SignedIn,
    Local,
}

pub struct Workspace {
    /// The tool windows on their way back here, one ticket per tool (`returns.rs`).
    returns: returns::Returns,

    /// Whether this is the panel's (`panel.rs`): only the chat, under its own head (`panel_view.rs`).
    panel: bool,
    /// Nexus, as the UI asks it things (`backend.rs`); the answers come in on `events`.
    gateway: gateway_access::GatewayAccess,
    auth: Auth,
    local_mode: local_mode::LocalMode,
    #[cfg(test)]
    account_view_fixture: bool,
    view: View,
    /// The organization this window shows and what belongs to it alone (`org_scope.rs`).
    org_scope: org_scope::OrgWindow,
    terminal_identity: Option<crate::windows::retention::Identity>,
    /// The session's title in the window head, drawn cached (`title_bar.rs`).
    title_bar: Entity<title_bar::TitleBar>,
    /// Whether this app has an agent API to ask (`nexus_desktop_core::agent::configured`): the sidebar shows the
    /// Assistant, and its page opens, only then. Read at start and when the settings are saved here, as the Nexus app
    /// reads it at boot.
    agent: bool,
    /// The Assistant's page while the account lasts, and its sidebar row's state (`assistant.rs`).
    assistant: assistant::Assistant,
    /// Each account's Assistant for the switcher, and the switch with the Assistant open (`account_states.rs`).
    accounts: account_states::AccountStates,
    theme: ThemeChoice,
    /// The one menu, popover or dialog open over the window (`overlay.rs`).
    overlay: Option<Overlay>,
    /// A Code session's pull request form (`pr_form.rs`). Not an overlay: it holds a typed title and description and
    /// a create in flight, so a popup opened over it leaves it. Opening a top bar panel replaces it.
    pr_form: Option<code_title::PrForm>,
    /// The sidebar: its layout, and its view with what is folded, hovered, dragged or filtered in it (`sidebar.rs`).
    sidebar: sidebar::SidebarFrame,
    /// The panel's Settings, while open: the App choices (`pages/desktop_app.rs`, compact), or none signed out.
    panel_settings: Option<panel_view::PanelSettings>,
    /// The panel's Move here: the chat the app window shows, and the watch on the app windows that keeps it current.
    main_chat: Option<SessionSummary>,
    /// One watch per app window, by its workspace: a window opened while the panel is open is watched as it opens.
    main_watch: Vec<(EntityId, Subscription)>,
    /// The chat Move here is opening.
    moving: Option<String>,
    /// The chat composer's team and web search (`chat_choices.rs`).
    choices: chat_choices::ChoicesState,
    chat_skills: chat_skills::SkillsState,
    /// The Nexus app's Code sessions store, for this Gateway and organization; `None` when there is none.
    code: Option<CodeStore>,
    /// The session list as last read: the read in flight, its error, the archived rows (`code_list.rs`).
    code_list: code_list::CodeList,
    projects: Vec<CodeProject>,
    /// What the window keeps for Code sessions apart from the open one's view: running clocks, shares, forks, diff
    /// comments, the top bar's fit and the Artifacts tab's page (`code_session.rs`).
    code_state: code_session::CodeSessionState,
    /// The Code session row under the pointer: its actions, and its card once the pointer rests.
    peek: session_peek::Peek,
    /// New session opened before the projects were read: it picks Code or a chat again once they are
    /// (`new_code.rs`, `settle_new_session`).
    new_session_unsettled: bool,
    /// This build's hold on the Code sessions (`code_run.rs`), shared by every window (`windows.rs`): `None` while the
    /// Nexus app owns them, and then the sessions are read-only here and `owner` says why.
    runner: Option<Rc<CodeRunner>>,
    /// The servers and the cloud machines (`machines.rs`), as the sidebar groups them.
    machine_source: Arc<crate::machines::Machines>,
    servers: Vec<crate::machines::ServerView>,
    /// Cloud on the Code screen: the new session's choice, its setup and repository, a machine's end (`cloud_view.rs`).
    /// The cloud machines and what is on its way to their sessions are its model (`cloud_ui.sessions`).
    cloud_ui: cloud_view::CloudUi,
    /// A server's commands report here, as the runner's do (`runs.rs`).
    relay: futures::channel::mpsc::UnboundedSender<CodeEvent>,
    _relay: Task<()>,
    /// Hears the servers change, and reads them again.
    _machines: Task<()>,
    /// Who owns the Code sessions store (`owner.rs`), and the scope its lock was last tried for.
    owner: Owner,
    code_scope: Option<String>,
    /// Tries the store's lock while the person takes over from the Nexus app.
    _take_over: Option<Task<()>>,
    /// The clone form and the "A folder on <server>" field, one owner (`clones.rs`).
    clones: clones::Clones,
    /// The agents on this computer, with their models, for the new-session form.
    code_agents: Vec<nexus_workbench::api::AgentInfo>,
    code_form: new_code::CodeForm,
    launch_motion: launch_motion::LaunchMotion,
    readiness: start_readiness::Readiness,
    /// The New session question about a project's own Claude settings (`claude_trust.rs`).
    claude_trust: claude_trust::Asks,
    /// The height of the area Code sessions draw in, kept across sessions (`command_tray::Pane`).
    code_pane: crate::command_tray::Pane,
    /// The floating composer's height, for the room under the transcript's end (`floating_dock.rs`).
    dock_height: floating_dock::DockHeight,
    /// The notice at the foot of the window, a view of its own (`notice_host.rs`).
    notices: Entity<notice_host::NoticeHost>,
    /// The other prompts over the window's content (`notice_host.rs`).
    prompts: notice_host::Prompts,
    /// The person's own projects and where each chat is filed (`sidebar_groups.rs`).
    groups: sidebar_groups::GroupsState,
    /// Where a closed Code session menu returns the focus, and its custom snooze field.
    session_anchor: Option<session_menu::SessionAnchor>,
    custom_snooze: Option<session_menu::CustomSnooze>,
    /// The open chat's share sheet.
    chat_share: Option<Entity<chat_share::ChatShare>>,
    /// The one title being renamed in place: a session's or chat's row, a session's title or the open chat's
    /// (`rename_form.rs`).
    rename: Option<rename_form::RenameSlot>,
    project_dialog: Option<project_dialog::ProjectDialogSlot>,
    /// Add artifacts, or Add to a session (`artifact_picker.rs`), while open or leaving.
    artifact_picker: Option<artifact_picker::ArtifactPicker>,
    /// Which side of its chip the where line's open menu takes (`menu_side.rs`).
    menu_side: menu_side::MenuSide,
    /// The new session's background, as picked on this computer (`backdrop.rs`).
    backdrop: backdrop::Choice,
    /// The moving background's clock and latest frame (`backdrop.rs`).
    backdrop_motion: backdrop::Motion,
    /// The chat list and the archived chats (`chat_sessions.rs`).
    chat_sessions: chat_sessions::ChatList,
    /// The open chat: which one it is, its title and whether it is archived (its own entity, with a change event),
    /// and its entries with the next entry's id (`open_chat.rs`).
    open_chat: open_chat::OpenChat,
    /// How the open chat's messages load: the loading flag, the warm read and the chats kept built (`warm_chat.rs`).
    chat_open: warm_chat::ChatOpening,
    notice: Option<SharedString>,
    /// The next turn id, the visible answer and the chats kept running off screen (`live_chat.rs`).
    chat_turns: live_chat::ChatTurns,
    gateway_account_authority: Option<crate::backend::ExecutionAuthority>,
    pending_account_authority: Option<crate::backend::ExecutionAuthority>,
    /// The open chat's Gateway run (`gateway_chat`).
    chat_run: gateway_chat::ChatRun,
    /// The window this workspace draws in, for work that starts where no `Window` is at hand (`gateway_chat`).
    window_handle: AnyWindowHandle,
    /// Rewind and editing a sent message (`chat_rewind.rs`).
    chat_edits: chat_rewind::ChatEdits,
    /// Follow-ups queued while a chat answers (`chat_queue.rs`).
    chat_queue: chat_queue::ChatQueue,
    /// The composer: its text, the notes and layout it shows and the model panel it opens (`composer.rs`).
    composer: composer::ComposerFrame,
    /// The composer's slash menu (`slash.rs`).
    slash: slash::SlashState,
    /// A line over the composer's text: dictation's notice or problem, or a note on what this build lacks.
    mic_note: Option<SharedString>,
    /// The images and files attached in the composer (`attachments.rs`), how many attaches are still being read, and
    /// whether files from outside are being dragged over the window.
    draft: crate::attachments::Draft,
    /// The owner of the draft the composer holds (`drafts.rs`), and its text and files as last stored.
    draft_slot: drafts::DraftSlot,
    /// Passages of answers and their replies waiting over a Code session's composer (`stacked_replies.rs`).
    replies: stacked_replies::Replies,
    /// A sent message's files while they go up in pieces (`uploads.rs`).
    uploading: Vec<uploads::Uploading>,
    file_drag: bool,
    dictation: MicState,
    /// A next prompt Gateway suggested after the last answer: the composer's placeholder, and Tab takes it.
    suggestion: Option<SharedString>,
    models: Vec<ModelChoice>,
    /// The free start's price cap per million output tokens, for an owner: the model menu marks what it pays for.
    free_start_max: Option<f64>,
    /// `None` is Auto.
    model: Option<ModelChoice>,
    /// The search palette's state ([`search`]).
    /// The artifact or page open in the Workbench's Artifacts tab (`page_panel.rs`).
    page: Option<page_panel::PagePanel>,
    /// Pages it showed lately, loaded but hidden, so going back to one is at once (`page_panel.rs`).
    kept_pages: Vec<page_panel::KeptPage>,
    /// A Code session's tools on the right (`side_pane.rs`).
    side: side_pane::SidePane,
    file_picker: file_picker::PickerState,
    /// The Agents tab's pull request section (`pull_card.rs`).
    pull_card: pull_card::PullCard,
    /// The main area as a cached view (`pane.rs`). The sidebar is a view of its own (`sidebar.view`).
    panes: Option<Entity<pane::Pane>>,
    /// The chat's and a Code session's transcripts as cached views, so a caret blink does not draw them (`pane.rs`).
    transcripts: pane::Transcripts,
    library: library_view::LibraryState,
    settings: settings_view::SettingsState,
    /// Setup lines' fixes run from this window: the way back from Settings and the terminal steps (`setup_fix.rs`).
    setup: setup_fix::FixState,
    /// The open page of `pages/`, as a place or a section of Settings.
    native_page: Option<(crate::pages::PageId, AnyView)>,
    models_page: models_view::ModelsState,
    /// The page being opened and the versions seen of each page (`page_opening.rs`).
    page_open: page_opening::PageOpening,
    inbox_state: inbox_view::InboxState,
    docs: docs_view::DocsState,
    issues: issues_view::IssuesState,
    /// Where the person has been, and where in that list they are (Back and Forward).
    journal: navigation::Journal,
    /// The entry whose copy button shows its check.
    copied: Option<usize>,
    _copied_reset: Option<Task<()>>,
    scroll: ScrollHandle,
    /// The open chat's messages as a list that lays out only the ones on screen (`transcript.rs`).
    chat_list: transcript::ChatList,
    /// Find in the open chat (`find_bar.rs`).
    find: find_bar::Find,
    /// Whether `render` brings what it derives up to date this frame, and the Workbench's layout at the last frame
    /// (`render_sync.rs`).
    render_sync: render_sync::RenderSync,
    /// The chat column's width at the last frame (`chat_column.rs`).
    chat_column: chat_column::ChatColumn,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
    _arrivals: Task<()>,
    /// Prompt links waiting for the account (`links.rs`), oldest first.
    pending_links: Vec<String>,
    /// A tray row asked of a window still signing in: done once it is ready (`dispatch.rs`).
    tray_pending: Option<dispatch::TrayPlace>,
    /// The launch's last place, a Code session of this computer, waiting for the store's first read in its scope
    /// (`last_place.rs`).
    last_place_waiting: Option<last_place::Waiting>,
    /// The sign-in page's view: its form and the sidebar's collapse onto it (`sign_in_view.rs`).
    sign_in: sign_in::SignInSlot,
    /// First-run onboarding: its saved state, the flow on screen and the welcome mark (`onboarding.rs`).
    onboarding: onboarding::Onboarding,
    /// What a prompt link asked for that could not be used, under the New session composer.
    link_note: Option<place_links::LinkNote>,
    /// The prompt stash's menu (`stash.rs`).
    stash_menu: stash::StashMenu,
    /// The selected host's plans as the usage line under the New session composer reads them (`plan_probe.rs`).
    plan_probe: plan_probe::PlanProbe,
    /// What Auto would run for the new session ([`auto_route_preview`]).
    auto_route: auto_route_preview::AutoRoutePreview,
    _code_poll: Task<()>,
    /// Moves the working line's elapsed time while a session starts or works.
    _working_tick: Task<()>,
    _inbox_polls: [Task<()>; 2],
    /// The measured send (`measure_send.rs`), while measuring.
    measure: measure_send::MeasureStep,
}

impl Workspace {
    pub fn new(
        gateway: Arc<dyn Backend>,
        events: UnboundedReceiver<Event>,
        arrivals: UnboundedReceiver<crate::links::Arrival>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_machine_source(
            gateway,
            events,
            arrivals,
            panel,
            machine_source::MachineSource::configured(),
            window,
            cx,
        )
    }

    fn with_machine_source(
        gateway: Arc<dyn Backend>,
        events: UnboundedReceiver<Event>,
        arrivals: UnboundedReceiver<crate::links::Arrival>,
        panel: bool,
        source: machine_source::MachineSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let machines = source.machines;
        // The system's light or dark, kept for the next launch's first frame (`appearance.rs`).
        crate::appearance::seen(window.appearance());
        // A theme's layout opens its tool once the window is up (`theme_layout.rs`). Not in the panel.
        if !panel {
            cx.defer_in(window, |this: &mut Self, window, cx| {
                theme_layout::start(this, window, cx)
            });
        }
        // The saved choice, not the system's appearance, from the first frame: a text view lays out with the kit's colours.
        apply_kit_theme(
            Palette::is_dark(settings_view::saved_theme(), window.appearance()),
            window,
            cx,
        );
        let sign_in_url = gateway.url().to_string();
        let update_toast = update_toast::UpdateToast::new(panel, cx);
        let revoked_notice = revoked_notice::RevokedNotice::new(panel, gateway.revoked(), cx);
        let offline_strip = offline_strip::OfflineStrip::new(panel, cx);
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .submit_on_enter(true)
                .auto_grow(1, 10)
        });
        let model_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models"));
        let library_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search titles and people"));
        let projects_mode = cx.new(|_| crate::models::projects_mode::ProjectsMode::default());
        let org = cx.new(|_| org_scope::OrgScope::default());
        // The organization's bots, only with `NEXUS_UI_BOTS` on (`models/bots.rs`); `sync_bots` decides per sign-in.
        let bots = crate::services::config::bots_enabled().then(|| cx.new(|_| crate::models::bots::Bots::default()));
        let composer = composer::ComposerFrame::new(
            &cx.entity(),
            |workspace: &mut Workspace, window, cx| {
                #[cfg(test)]
                pane::drawn::record(pane::Region::Composer);
                let _timed = crate::measure::renders::composer();
                let palette = Palette::for_choice(workspace.theme, window.appearance());
                workspace.render_composer(palette, cx).into_any_element()
            },
            composer,
            model_search.clone(),
            window,
            cx,
        );
        let mut subscriptions = vec![
            // What the composer asks for: send, stop, a model (`composer.rs`).
            cx.subscribe_in(&composer.model, window, |this, _, event, window, cx| {
                // The composer holds the draft of what is on screen (`drafts.rs`): keep it as it is typed.
                if *event == composer::ComposerEvent::Edited {
                    this.sync_draft(window, cx);
                }
                this.on_composer_event(event, window, cx)
            }),
            cx.subscribe_in(&model_search, window, |this, state, event: &InputEvent, _, cx| {
                let InputEvent::Change = event else { return };
                let query = state.read(cx).value().to_string();
                let changed = this.composer.edit(cx, |composer, _| {
                    let changed = picker_navigation::query_changed(&mut composer.picker.query, &query);
                    if changed {
                        composer.picker.cursor = 0;
                        composer.picker.cursor_on_open = false;
                        composer.picker.visible_rows.clear();
                        composer.picker.to_top();
                    }
                    changed
                });
                if changed {
                    this.reveal_model_cursor(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&library_search, window, |this, state, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.library.query = state.read(cx).value().to_string();
                    cx.notify();
                }
            }),
            // Focus in or out changes what the person looks at (`notify.rs`): draw again. A window that takes the focus
            // is where the tray, notifications and links go next (`windows.rs`).
            cx.observe_window_activation(window, |this, window, cx| {
                // The activity heartbeat goes only while a window has the focus (`usage.rs`).
                nexus_desktop_core::signals::focus(&usage::window_key(window), window.is_window_active());
                if this.panel {
                    // The panel closes when it loses the focus (`panel.rs`).
                    crate::panel::focus_changed(window.is_window_active(), cx);
                } else if window.is_window_active() {
                    crate::windows::focused(cx, window.window_handle().window_id());
                    this.activated(cx);
                }
                if !window.is_window_active() {
                    crate::ui::clipboard::cancel_window(window.window_handle().window_id(), cx);
                    this.code_state.card_input.blur();
                    this.dismiss_cite(cx);
                }
                // What the person looks at, so its session is not notified (`seen.rs`).
                this.tell_viewing(window, cx);
                crate::motion::caret_follows_focus(window, cx);
                crate::web::app_focused(window.is_window_active() || cx.active_window().is_some());
                cx.notify()
            }),
            cx.observe_window_visibility(window, |this, _, window, cx| {
                this.sync_team_presence(window, cx);
                cx.notify();
            }),
            // A resize closes the cite toolbar over a selection (`cite_selection.rs`).
            cx.observe_window_bounds(window, |this, window, cx| this.cite_window_changed(window, cx)),
            // The system went light or dark: the kit follows the choice, which may be System (`apply_kit_theme`).
            cx.observe_window_appearance(window, |this, window, cx| {
                crate::appearance::seen(window.appearance());
                apply_kit_theme(Palette::is_dark(this.theme, window.appearance()), window, cx);
                cx.notify();
            }),
        ];
        // Projects on or off, and the Gateway's projects (`models/projects_mode.rs`, `org_scope.rs`).
        subscriptions.extend(Self::follow_projects(&projects_mode, cx));
        // The organization shown, and what leaves with it (`org_scope.rs`).
        subscriptions.extend(Self::follow_org(&org, cx));
        // A bot deleted from its menu: its row and page go, with a notice (`sidebar_bot_menu.rs`).
        subscriptions.extend(
            bots.as_ref()
                .map(|bots| sidebar_bot_menu::BotMenu::follow_bots(bots, window, cx)),
        );
        // New session in a Gateway project follows its cloud default as statuses arrive (`cloud_default.rs`).
        subscriptions.push(cx.observe_in(&projects_mode, window, |this, _, window, cx| {
            this.follow_cloud_default(window, cx)
        }));
        // A window that opens without the focus starts with a still caret.
        crate::motion::caret_follows_focus(window, cx);
        // Esc and Tab are read before any keybinding: the composer binds both for itself, and bindings run before
        // key listeners.
        // The prompt stash is every window's: a change in one shows in the others (`stash.rs`).
        stash::init(cx);
        drafts::init(cx);
        subscriptions.push(cx.observe_global::<drafts::ComposerDrafts>(|_, cx| cx.notify()));
        // A caret moved onto a `/skill` token, with no list read yet, reads it. Typing reads it as it types
        // (`chat_skills_typed`); a blink or any other change finds the list read, or no token, and does nothing.
        subscriptions.push(cx.observe(&composer.text, |this, _, cx| this.chat_skills_caret(cx)));
        subscriptions.push(cx.observe_global::<stash::PromptStash>(|_, cx| cx.notify()));
        // A sign-in saved in Settings › Cloud: the new session's card shows the account the page saved, so a step the
        // person finished leaves the card without a restart (`pages/cloud.rs`).
        subscriptions.push(
            cx.observe_global_in::<crate::pages::CloudSetupChanged>(window, |this, window, cx| {
                if crate::cloud::get().is_some() && (this.cloud_ui.on || this.cloud_ui.account.is_some()) {
                    this.load_cloud_account(window, cx);
                }
            }),
        );
        subscriptions.push(
            cx.observe_global_in::<crate::pages::CloudAccountSaved>(window, |this, window, cx| {
                let saved = cx.global::<crate::pages::CloudAccountSaved>();
                if saved.revision <= this.cloud_ui.account_revision
                    || this.cloud_identity(cx).as_ref() != Some(&saved.owner)
                {
                    return;
                }
                this.cloud_ui.account_revision = saved.revision;
                this.cloud_account_read(Ok(saved.account.clone()), window, cx);
                cx.notify();
            }),
        );
        // A notify on the Workspace is what makes `render` bring its derived state up to date (`render_sync.rs`). The
        // composer's draft and placeholder follow the view, the open chat, the turn state and the drafts store (whose
        // changes notify the Workspace, above): they follow them here, after the change, whether or not the window draws.
        // Typing keeps the draft as it types (`ComposerEvent::Edited`).
        let workspace = cx.entity();
        let render_sync_observer = cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.render_sync.changed();
            if !this.panel {
                // A queued message rewritten in the composer that left the queue another way ends its edit first.
                this.follow_queued_edit(window, cx);
                this.follow_chat_rewrite(window, cx);
                this.sync_draft(window, cx);
                this.sync_placeholder(window, cx);
            }
        });
        let notices = notice_host::NoticeHost::mount(&mut subscriptions, panel, window, cx);
        let crash_prompt = crash_prompt::CrashPrompt::mount(&mut subscriptions, window, cx);
        let usage_prompt = usage_prompt::UsagePrompt::mount(cx);
        let outside_prompt = outside_prompt::OutsidePrompt::mount(cx);
        let restart_prompt = restart_prompt::RestartPrompt::mount(&mut subscriptions, window, cx);
        let remote_control_prompt = remote_control_prompt::RemoteControlPrompt::mount(&mut subscriptions, window, cx);
        let device_notice = cx.new(|_| device_notice::DeviceNotice::default());
        let this = cx.entity().downgrade();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            nexus_desktop_core::signals::input(&usage::window_key(window));
            let _ = this.update(cx, |this, cx| {
                // A binding can consume the press before the workspace receives key-down.
                if this.window_handle.window_id() == window.window_handle().window_id() {
                    this.code_state.card_input.press(&event.keystroke);
                }
                this.on_keystroke(&event.keystroke, window, cx);
            });
        }));
        let events_task = Self::listen(events, window, cx);
        // A later launch, with or without prompt links (`links.rs`).
        let arrivals_task = cx.spawn_in(window, async move |this, cx| {
            let mut arrivals = arrivals;
            while let Some(arrival) = arrivals.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.arrived(arrival, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // While the Nexus app runs the Code sessions, it writes them as they run: read them again every few seconds.
        // When this build runs them, its own events say when to read (`on_code_events`).
        let code_poll = cx.spawn(async move |this, cx| {
            // The store's files say when to read; the timer is the net under it (and the only source when the folder
            // can't be watched).
            // Native watcher callbacks wake from OS threads. Headless tests use the deterministic polling fallback.
            let watch = if cfg!(test) {
                None
            } else {
                crate::wakeups::store_changes()
            };
            let (_watcher, mut changes) = match watch {
                Some((watcher, changes)) => (Some(watcher), Some(changes)),
                None => (None, None),
            };
            loop {
                let net = if changes.is_some() { CODE_NET } else { CODE_POLL };
                let timer = cx.background_executor().timer(crate::wakeups::pace(net, cx));
                match &mut changes {
                    Some(changes) => {
                        futures::select_biased! {
                            changed = changes.next().fuse() => {
                                if changed.is_none() {
                                    break;
                                }
                                // A write comes as several events: take them as one.
                                cx.background_executor().timer(CODE_SETTLE).await;
                                while changes.try_recv().is_ok() {}
                            }
                            _ = timer.fuse() => {}
                        }
                    }
                    None => timer.await,
                }
                let read = this.update(cx, |this, cx| {
                    if this.runner.is_none() && !this.connection_open() {
                        this.refresh_code(cx)
                    }
                });
                if read.is_err() {
                    break;
                }
            }
        });
        let working_tick = cx.spawn(async move |this, cx| {
            // The sidebar's Keep awake card follows the worker: redraw when what holds the computer changed.
            let mut awake_seen = crate::keep_awake::version();
            loop {
                cx.background_executor()
                    .timer(crate::wakeups::pace(code_view::WORKING_TICK, cx))
                    .await;
                let awake = crate::keep_awake::version();
                let awake_changed = std::mem::replace(&mut awake_seen, awake) != awake;
                let ticked = this.update(cx, |this, cx| {
                    if this.connection_open() {
                        return;
                    }
                    if matches!(this.view, View::Code(_) | View::NewCode | View::Chat) {
                        this.probe_readiness(cx);
                    }
                    let machine_waits =
                        matches!(this.view, View::Code(_) | View::NewCode) && this.retry_waiting_machine();
                    // The plans on screen went stale or the plan book learned something: read again, and redraw. The
                    // probe also meets any other change of what it reads that no event called it for.
                    let plans_stale = matches!(&this.view, View::Code(_) | View::NewCode)
                        && this.plan_probe.stale(crate::plan_book::changes());
                    this.probe_plans_in_view(cx);
                    if machine_waits
                        || matches!(&this.view, View::Code(view) if view.working_since.is_some())
                        || plans_stale
                        || this.cache_clock_ticking()
                        || awake_changed
                    {
                        cx.notify();
                    }
                });
                if ticked.is_err() {
                    break;
                }
            }
        });
        // The unread count while signed in, and the Inbox's list while it is open.
        let count_poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::wakeups::pace(INBOX_COUNT_POLL, cx))
                    .await;
                let alive = this.update(cx, |this, _| {
                    if let Some(account) = this.account_gateway() {
                        account.load_inbox();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let list_poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::wakeups::pace(INBOX_LIST_POLL, cx))
                    .await;
                let alive = this.update(cx, |this, _| {
                    if matches!(this.view, View::Inbox) && matches!(this.auth, Auth::SignedIn) {
                        this.reload_inbox();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // The servers: every window shows them, and the first one connects them (`machines.rs`).
        machines.set_gateway(&sign_in_url);
        let local_providers_opt_in = crate::local_providers_opt_in::get(cx).clone();
        if !local_providers_opt_in.enabled() && source.restore_sign_in {
            machines.sync(&crate::desktop_settings::load());
        }
        let watched_machines = machines.clone();
        let machines_task = cx.spawn(async move |this, cx| {
            let mut changes = watched_machines.subscribe();
            while let Some(change) = changes.next().await {
                // A burst of pushes is read once; streamed text alone only draws the open view again.
                let mut streamed = change.streamed;
                while let Ok(change) = changes.try_recv() {
                    streamed &= change.streamed;
                }
                let changed = this.update(cx, |this, cx| {
                    if streamed {
                        this.sync_stream(cx);
                    } else {
                        this.machines_changed(cx);
                    }
                });
                if changed.is_err() {
                    break;
                }
            }
        });
        let (relay, relayed) = futures::channel::mpsc::unbounded::<CodeEvent>();
        let relay_task = cx.spawn_in(window, async move |this, cx| {
            let mut relayed = relayed;
            while let Some(event) = relayed.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.on_code_events(vec![event], window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Who is signed in, when `main.rs` already read it: the first frame is the workspace or the sign-in card.
        let remembered_local = !panel && local_providers_opt_in.enabled() && crate::paths::local_workspace_remembered();
        let first_auth = startup::first_auth(
            if source.restore_sign_in {
                gateway.saved_sign_in()
            } else {
                None
            },
            remembered_local,
        );
        if source.restore_sign_in {
            gateway.restore();
        }
        let this = cx.entity();
        let center_pane = cx.new(|cx| pane::Pane::new(&this, pane::Region::Center, cx));
        let sidebar_filter = sidebar_filter::SidebarFilter::default();
        let sidebar_marks = sidebar_marks::Marks::new(&sidebar_filter.scroll, cx);
        let sidebar_host = sidebar_host::host(&this);
        let sidebar_edge_cue =
            sidebar_edge_cue::EdgeCue::new(sidebar_host.clone(), &sidebar_marks, &sidebar_filter.scroll, cx);
        let sidebar =
            cx.new(|cx| sidebar::Sidebar::new(sidebar_host, sidebar_filter, sidebar_marks, sidebar_edge_cue, cx));
        subscriptions.push(cx.subscribe_in(
            &sidebar,
            window,
            |this, _, event: &sidebar::SidebarEvent, window, cx| this.on_sidebar_event(event, window, cx),
        ));
        let open_chat = open_chat::OpenChat::new("New chat".into(), cx, |_, cx| cx.notify());
        let transcripts = pane::Transcripts::new(&this, &center_pane, open_chat.entries_entity(), cx);
        let title_bar = cx.new(|cx| title_bar::TitleBar::new(&this, cx));
        let code_transcript = cx.new(|cx| code_view::CodeTranscript::new(&this, cx));
        subscriptions.push(
            cx.subscribe(&code_transcript, |this, _, event: &code_view::CodeViewEvent, cx| {
                this.on_code_view_event(event, cx)
            }),
        );
        let mut workspace = Workspace {
            returns: Default::default(),

            panel,
            gateway: gateway_access::GatewayAccess::new(gateway),
            auth: if matches!(first_auth, Auth::Local) {
                Auth::Restoring
            } else {
                first_auth
            },
            local_mode: local_mode::LocalMode {
                #[cfg(test)]
                isolated: !source.restore_sign_in,
                opt_in: local_providers_opt_in,
                remembered: remembered_local,
                ..Default::default()
            },
            #[cfg(test)]
            account_view_fixture: false,
            view: View::Chat,
            org_scope: org_scope::OrgWindow::new(org, projects_mode, bots),
            terminal_identity: None,
            title_bar,
            agent: agent_configured(),
            theme: settings_view::saved_theme(),
            overlay: None,
            pr_form: None,
            panel_settings: None,
            main_chat: None,
            main_watch: Vec::new(),
            moving: None,
            choices: Default::default(),
            chat_skills: Default::default(),
            code: None,
            code_list: Default::default(),
            projects: Vec::new(),
            code_state: code_session::CodeSessionState::new(code_transcript, window),
            peek: session_peek::Peek::default(),
            new_session_unsettled: false,
            runner: None,
            machine_source: machines.clone(),
            servers: machines.servers(),
            cloud_ui: cloud_view::CloudUi::new(machines.cloud(), window, cx),
            relay,
            _relay: relay_task,
            _machines: machines_task,
            owner: Owner::Unknown,
            code_scope: None,
            _take_over: None,
            clones: Default::default(),
            code_agents: Vec::new(),
            code_form: new_code::CodeForm::default(),
            launch_motion: Default::default(),
            readiness: Default::default(),
            claude_trust: Default::default(),
            code_pane: Default::default(),
            dock_height: Default::default(),
            notices,
            prompts: notice_host::Prompts::new(
                update_toast,
                revoked_notice,
                device_notice,
                offline_strip,
                crash_prompt,
                usage_prompt,
                outside_prompt,
                restart_prompt,
                remote_control_prompt,
            ),
            groups: Default::default(),
            session_anchor: None,
            custom_snooze: None,
            chat_share: None,
            rename: None,
            project_dialog: None,
            artifact_picker: None,
            menu_side: Default::default(),
            backdrop: backdrop::Choice::load(),
            backdrop_motion: Default::default(),
            chat_sessions: chat_sessions::ChatList::new(cx, |_, cx| cx.notify()),
            open_chat,
            chat_open: warm_chat::ChatOpening::default(),
            notice: None,
            chat_turns: live_chat::ChatTurns::default(),
            gateway_account_authority: None,
            pending_account_authority: None,
            chat_run: gateway_chat::ChatRun::default(),
            window_handle: window.window_handle(),
            chat_edits: chat_rewind::ChatEdits::default(),
            chat_queue: chat_queue::ChatQueue::new(window, cx),
            composer,
            slash: Default::default(),
            mic_note: None,
            draft: Default::default(),
            draft_slot: Default::default(),
            replies: stacked_replies::Replies::new(window, cx),
            uploading: Vec::new(),
            file_drag: false,
            dictation: MicState::new(),
            suggestion: None,
            models: Vec::new(),
            free_start_max: None,
            model: None,
            sidebar: sidebar::SidebarFrame {
                view: sidebar,
                // Open or shut as the person left it at the last quit; a panel has none.
                open: !panel && crate::paths::sidebar_open().unwrap_or(true),
                size: sidebar_resize::SidebarSize::new(cx),
                toggles: 0,
            },
            page: None,
            kept_pages: Vec::new(),
            side: side_pane::SidePane::new(),
            file_picker: file_picker::PickerState::default(),
            pull_card: pull_card::PullCard::new(cx),
            panes: Some(center_pane),
            transcripts,
            library: library_view::LibraryState::new(library_search),
            settings: settings_view::SettingsState::new(window, cx),
            setup: Default::default(),
            native_page: None,
            assistant: Default::default(),
            accounts: Default::default(),
            models_page: models_view::ModelsState::new(window, cx),
            page_open: Default::default(),
            inbox_state: inbox_view::InboxState::new(),
            docs: docs_view::DocsState::new(),
            issues: issues_view::IssuesState::new(),
            journal: navigation::Journal::default(),
            copied: None,
            _copied_reset: None,
            scroll: ScrollHandle::new(),
            chat_list: transcript::ChatList::new(),
            find: Default::default(),
            render_sync: render_sync::RenderSync::new().observed_by(render_sync_observer),
            chat_column: Default::default(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
            _events: events_task,
            _arrivals: arrivals_task,
            // The launch's links are an app window's.
            pending_links: if panel {
                Vec::new()
            } else {
                crate::links::launch_links()
            },
            tray_pending: None,
            last_place_waiting: None,
            link_note: None,
            stash_menu: Default::default(),
            sign_in: sign_in::SignInSlot::new(&sign_in_url, window, cx),
            plan_probe: Default::default(),
            auto_route: Default::default(),
            _code_poll: code_poll,
            _working_tick: working_tick,
            _inbox_polls: [count_poll, list_poll],
            measure: if panel {
                measure_send::MeasureStep::Done
            } else {
                Default::default()
            },
            onboarding: onboarding::Onboarding::new(cx),
        };
        workspace.side.side_chat_arc = Some(cx.new(|_| side_chat_status::TurningMark));
        if remembered_local
            && matches!(workspace.auth, Auth::Restoring)
            && workspace.gateway.saved_sign_in() == Some(false)
        {
            workspace.enter_local(local_mode::Entry::Launch, window, cx);
        }
        // Signed out at launch: the workspace's sidebar collapses onto the sign-in card (`startup.rs`).
        if matches!(workspace.auth, Auth::SignedOut { .. }) {
            workspace.collapse_to_sign_in(cx);
        }
        // Signed in at launch: a first-run flow left half way resumes (`onboarding.rs`).
        if matches!(workspace.auth, Auth::SignedIn) {
            workspace.onboarding_at_launch();
        }
        // For trying the Artifacts tab on any address: `NEXUS_WEB_URL=https://... nexus-desktop-gpui`.
        if let Some(url) = crate::services::config::web_url()
            && !panel
            && workspace.account_gateway().is_some()
        {
            let frame = crate::gateway::PageFrame {
                url,
                title: None,
                path: String::new(),
                version_key: None,
                mint: None,
            };
            workspace.open_page(frame, window, cx);
        }
        workspace
    }

    fn handle(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        use std::sync::atomic::Ordering::SeqCst;
        let event = match event {
            Event::SignInCode { ref cancelled, .. }
                if cancelled.load(SeqCst) || !matches!(self.auth, Auth::Checking) =>
            {
                return;
            }
            Event::DeviceSignInFailed { cancelled, error } => {
                if cancelled.load(SeqCst) || !matches!(self.auth, Auth::Checking | Auth::Waiting { .. }) {
                    return;
                }
                Event::SignInFailed(error)
            }
            event => event,
        };
        if self.is_local() && matches!(event, Event::SignInCode { .. } | Event::SignInFailed(_)) {
            return;
        }
        if self.handle_detached_chat(&event, cx) {
            return;
        }
        // The entries tell the transcript themselves, which draws it again (`transcript/view.rs`).
        let entries_told = live_chat::event_turn(&event) == self.chat_turns.asking && self.chat_turns.asking.is_some();
        if entries_told {
            self.open_chat
                .edit_entries(cx, |entries, cx| live_chat::update_entries(entries, &event, cx));
        }
        // A delta changes only the answer's text: the sidebar and the tray menu stay as they are.
        let streamed = matches!(event, Event::Delta { .. });
        match event {
            Event::ReadSnapshot {
                epoch,
                expected,
                event,
                revision,
            } => {
                if epoch.load(std::sync::atomic::Ordering::SeqCst) == expected {
                    if revision.as_ref().is_none_or(|(version, expected)| {
                        version.load(std::sync::atomic::Ordering::SeqCst) == *expected
                    }) {
                        if matches!(&*event, Event::Account(_)) {
                            self.pending_account_authority =
                                Some(crate::backend::ExecutionAuthority::from_read(epoch.clone(), expected));
                        }
                        self.handle(*event, window, cx);
                    } else {
                        // A read can wait in the UI queue after a local write completes.
                        // Reload the active dataset rather than replaying its old snapshot.
                        let Some(account_gateway) = self.account_gateway() else {
                            return;
                        };
                        match *event {
                            Event::Account(_) => account_gateway.load_account(),
                            Event::Models(_) | Event::Catalog(_) => account_gateway.list_models(),
                            Event::Spend(_) | Event::OwnBudget(_) | Event::FreeStartMax(_) => {
                                account_gateway.load_pays()
                            }
                            Event::Providers(_) => account_gateway.list_providers(),
                            Event::Sessions(_) => account_gateway.list_sessions(),
                            Event::OrgSettings(_) => account_gateway.load_org_settings(),
                            Event::Inbox(_) => account_gateway.load_inbox(),
                            Event::NotificationSettings(_) => account_gateway.load_notification_settings(),
                            Event::MonthReport(_) => account_gateway.load_month_report(),
                            // Through the window: theme sync off asks the account nothing.
                            Event::ColourTheme(_) => self.load_colour_theme(),
                            Event::Tokens(_) => account_gateway.list_tokens(),
                            Event::Notifications { .. } if matches!(self.view, View::Inbox) => self.reload_inbox(),
                            Event::Library(_) if matches!(self.view, View::Library) => account_gateway
                                .load_library(self.org_scope.account(cx).map(|account| account.org.clone())),
                            // The open page's ⋯ waits on the lists too.
                            Event::Library(_) if self.page.is_some() => self.reload_library(cx),
                            Event::ChatRead { id, .. }
                                if self.open_chat.head(cx).is(&id) && self.chat_turns.asking.is_none() =>
                            {
                                self.read_chat(id)
                            }
                            _ => {}
                        }
                    }
                }
            }
            Event::ChatRead { read, id, cached, chat } => {
                if self.chat_run.at.is_some() && self.chat_binding_current(cx) {
                    let apply = self.chat_open.read.receive(&id, read, cached);
                    if !cached && !matches!(apply, warm_chat::Apply::Ignore) {
                        if let Ok(chat) = &chat {
                            self.gateway_chat_metadata(&id, chat, cx);
                        }
                    }
                    return;
                }
                if self.open_chat.head(cx).is(&id) && self.chat_turns.asking.is_none() {
                    match self.chat_open.read.receive(&id, read, cached) {
                        warm_chat::Apply::Replace => {
                            self.chat_open.loading = true;
                            self.handle(Event::Opened(chat), window, cx);
                        }
                        warm_chat::Apply::Metadata => {
                            if let Ok(chat) = chat {
                                self.open_chat
                                    .edit_entries(cx, |entries, _| transcript::fill_meta(entries, &chat.messages));
                            }
                        }
                        warm_chat::Apply::Ignore => {}
                    }
                }
            }
            Event::SignedIn => {
                self.gateway.accept_sign_in();
                let came_from_local = self.is_local() || self.local_mode.signing_in;
                self.discard_private_terminals(cx);
                // Another sign-in or organization: the pages kept loaded are the last one's.
                self.drop_kept_pages();
                // A new sign-in over an account, as another window's organization switch: nothing of the old one stays.
                if self.org_scope.account(cx).is_some() {
                    self.leave_org(cx);
                }
                if came_from_local {
                    self.leave_local(Auth::SignedIn, window, cx);
                    self.onboarding_after_sign_in();
                } else {
                    let before = std::mem::replace(&mut self.auth, Auth::SignedIn);
                    self.auth_moved(&before, cx);
                }
                // What waited on a Nexus sign-in goes on once this sign-in's account is read (`nexus_sign_in.rs`).
                self.setup.signed_in = true;
                if let Some(account) = self.account_gateway() {
                    account.update_release_access();
                    account.update_workspace_services(self.runner.is_some() && self.byo_entry());
                    #[cfg(test)]
                    let isolated = self.local_mode.isolated;
                    #[cfg(not(test))]
                    let isolated = false;
                    if !isolated && (!self.panel || !self.local_mode.opt_in.enabled()) {
                        account.sync_machines(&self.machine_source, &crate::desktop_settings::load());
                    }
                }
                // A page built for an older credential must be rebuilt when the new account arrives.
                if self.byo_entry() {
                    self.settings.shell.views.clear();
                    self.native_page = None;
                    if let View::Settings(section) = self.view {
                        self.open_settings(section, window, cx);
                    }
                }
                self.move_to_pinned_org(cx);
                // The last run's crash waits for a sign-in that can send it, in an app window.
                if !self.panel {
                    self.take_crash(window, cx);
                    let projects = self.runner.as_ref().map(|runner| runner.projects());
                    let signed_in_at = crate::paths::signed_in_at(self.gateway.url());
                    let prompt = &self.prompts.remote_control_prompt;
                    prompt.update(cx, |prompt, cx| prompt.ask(projects, signed_in_at, cx));
                }
                if let Some(account) = self.account_gateway() {
                    account.list_sessions();
                    account.list_models();
                    account.load_pays();
                    account.load_account();
                    account.load_inbox();
                }
                // When Gateway vouches for the person's devices, this computer registers itself now, with no visit to
                // Settings › Devices. Tests' fake backends do not serve the device directory.
                #[cfg(not(test))]
                if !self.panel
                    && let Some(account) = self.account_gateway()
                {
                    let key_changed = self.runner.as_ref().map(|runner| runner.device_key_changed());
                    crate::pages::register_this_computer(account, key_changed, cx);
                }
                // A device that signed in to this account lately shows a card until an older device answers it.
                #[cfg(not(test))]
                if !self.panel {
                    let account = self.account_gateway();
                    self.prompts
                        .device_notice
                        .update(cx, |notice, cx| notice.watch(account, cx));
                }
                // A recent chat goes now; the other rows wait for the account.
                self.tray_ready(window, cx);
                // Until the account says which organization, use the one the Nexus app was last in.
                if self.code.is_none()
                    && !came_from_local
                    && self
                        .runner
                        .as_ref()
                        .is_none_or(|runner| runner.service_handoff() == crate::code_run::ServiceHandoff::Ready)
                    && let Some(org) = crate::desktop_settings::load().org
                {
                    self.open_code_store(&org, window, cx);
                }
                // The projects of the account this sign-in was last in, before (or, offline, without) its account read.
                self.projects_signed_in(cx);
            }
            Event::Account(account) => {
                let authority = self.pending_account_authority.take();
                self.accept_navigation_identity(&account, cx);
                self.gateway_account_authority = authority.filter(|authority| authority.current());
                let new_owner = cloud_view::new_owner(self.org_scope.account(cx), &account);
                // Another organization with no `SignedIn` before it: leave the old one here, and read the new one's.
                if self
                    .org_scope
                    .account(cx)
                    .is_some_and(|before| before.org != account.org)
                {
                    self.leave_org(cx);
                    self.org_pays_changed(cx);
                    if let Some(account) = self.account_gateway() {
                        account.list_sessions();
                        account.load_inbox();
                    }
                } else if new_owner {
                    if self.org_scope.account(cx).is_some() {
                        self.onboarding.forget_plans();
                    }
                    self.forget_owner_cloud(cx);
                }
                // A view fixture still accepts the real read envelope and Account identity above.
                // It does not start local Code resources or background account datasets.
                #[cfg(test)]
                if self.account_view_fixture {
                    self.org_scope.entity.update(cx, |scope, cx| {
                        scope.enter(account, cx);
                        scope.mark_had_account();
                    });
                    return;
                }
                // An organization switch is another sign-in for the cloud machines.
                if let Some(account) = self.account_gateway() {
                    account.update_workspace_services(false);
                }
                self.open_code_store(&account.org.clone(), window, cx);
                // A handle rename leaves the organization's sessions and sidebar under the old handle: move them.
                self.follow_org_rename(&account, window, cx);
                let before = self.org_scope.account(cx).map(|account| account.org.clone());
                self.account_read(before.as_deref(), &account.org);
                // Projects on or off for this organization: its saved mode now, the probe's answer later.
                self.projects_account_read(&account, cx);
                // A chat of the organization left behind is not this one's: sent in, it would go to the old session.
                // The window lands as an idle one does (`last_place::landing`).
                if self.org_scope.had_account(cx)
                    && before.as_deref() != Some(account.org.as_str())
                    && matches!(self.view, View::Chat)
                    && self.open_chat.head(cx).id().is_some()
                {
                    self.reset_chat(cx);
                }
                // The panel is Ask Nexus: it stays on its chat and never lands on New session.
                let idle = !self.panel && matches!(self.view, View::Chat) && self.open_chat.head(cx).id().is_none();
                // The first account of the launch, which the dev hook below is for.
                static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                let launch = !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed);
                let land = last_place::landing(
                    before.as_deref(),
                    &account.org,
                    idle,
                    launch || self.org_scope.had_account(cx),
                );
                self.load_groups(&account.org);
                if before.as_deref() != Some(account.org.as_str()) {
                    self.enter_org_accounts(&account.org, cx);
                }
                self.org_scope.entity.update(cx, |scope, cx| scope.enter(account, cx));
                if let (Some(runner), Some(scope)) = (&self.runner, &self.code_scope) {
                    self.set_mcp_setup_target(runner, scope, cx);
                }

                // Who may fix what, for the setup lines (`setup_fix.rs`).
                self.read_setup_access(cx);
                self.open_onboarding_plan(window, cx);
                // The Assistant is the account's own: its row reads this account's marks.
                self.assistant_account(cx);
                // The switcher's rows and the other accounts' Assistants (`account_states.rs`).
                self.read_account_orgs(cx);
                self.start_account_polls(cx);
                // After the account is the new organization's: the reload asks for its repositories and its answer is
                // kept (`load_cloud_repos` guards on the account that is current when it answers).
                if new_owner {
                    self.reload_owner_cloud(window, cx);
                }
                cloud_saved::SavedStarts::restore(self, window, cx);
                // Not at a window's first account: its view reads what it needs as it opens.
                if self.org_scope.had_account(cx)
                    && before.as_deref() != self.org_scope.account(cx).map(|account| account.org.as_str())
                {
                    self.org_entered(cx);
                } else if !self.org_scope.had_account(cx) && self.sidebar.state(cx).archived_open {
                    // The "Archived" group was left open at the last quit (`sidebar_folds.rs`): read its rows.
                    self.load_archived(cx);
                }
                self.org_scope.entity.update(cx, |scope, _| scope.mark_had_account());
                match self.view {
                    View::Settings(section) => self.rebind_navigation_settings(section, window, cx),
                    View::Page(id) if self.native_page.is_none() => self.open_native(id, window, cx),
                    _ => {}
                }
                self.load_diff_comments(cx);
                // For checking a page without clicking to it: `NEXUS_OPEN_PAGE=settings/members nexus-desktop-gpui`,
                // `code/new` for a new Code session, `code/<id>` for one session, `inbox`, `artifacts`,
                // `setup[/plan|/project]` for Set up Nexus at a step, or `agent?c=<id>` for the Assistant on a
                // conversation. Read once.
                let restored_primary = self.restore_primary_terminals(window, cx);
                let page = launch.then(crate::services::config::open_page).flatten();
                match page {
                    Some(path) if path == "code/new" => self.open_new_code(window, cx),
                    // `code/<session id>`: a Code session's transcript.
                    Some(path) if path.starts_with("code/") => self.open_code(&path["code/".len()..], window, cx),
                    Some(path) if path == "inbox" => self.open_inbox(window, cx),
                    Some(path) if path == "artifacts" => self.open_library(window, cx),
                    // Set up Nexus, as the person menu starts it, at a step: `setup`, `setup/plan`, `setup/project`.
                    Some(path) if path == "setup" || path.starts_with("setup/") => {
                        self.open_setup_at(&path, window, cx)
                    }
                    // `pull/<session id>`: a Code session's pull request page.
                    Some(path) if path.starts_with("pull/") => self.open_pull(&path["pull/".len()..], window, cx),
                    // The Workbench's Browser with a tab per address: `browser?url=<a>&url=<b>`.
                    Some(path) if path.starts_with("browser?") => self.open_side_browser(&path, window, cx),
                    // The Models view on a tab: `models` or `models/providers`.
                    Some(path) if path == "models" || path == "models/providers" => {
                        if path.ends_with("/providers") {
                            self.models_page.tab = models_view::ModelsTab::Providers;
                        }
                        self.open_models(window, cx)
                    }
                    // The Assistant on a conversation, as a notification's click opens it: `agent?c=<id>`.
                    Some(path) if path.starts_with("agent?c=") => {
                        let id = path.trim_start_matches("agent?c=").to_string();
                        self.open_agent(Some(id), window, cx)
                    }
                    // The search palette with a query typed: `palette?q=dark mode`.
                    Some(path) if path.starts_with("palette?q=") => {
                        let query = path["palette?q=".len()..].to_string();
                        self.open_palette_with(&query, window, cx);
                    }
                    Some(path) if path.starts_with("settings?q=") => {
                        let query = path["settings?q=".len()..].to_string();
                        self.open_settings(SettingsSection::Appearance, window, cx);
                        self.settings
                            .shell
                            .query
                            .update(cx, |state, cx| state.set_value(query.clone(), window, cx));
                        self.settings.shell.query_text = query;
                        self.settings.shell.searching = true;
                        self.settings.shell.results_selected.set(Some(0));
                    }
                    Some(path) if crate::pages::skills::Target::parse(&path).is_some() => {
                        if let Some(target) = crate::pages::skills::Target::parse(&path) {
                            self.open_skills_target(target, window, cx);
                        }
                    }
                    Some(path) if settings_registry::resolve_field(&path).is_some() => {
                        if let Some((section, anchor)) = settings_registry::resolve_field(&path) {
                            self.open_settings_field(section, anchor, window, cx);
                        }
                    }
                    Some(path) if settings_registry::resolve(&path).is_some() => {
                        if let Some(section) = settings_registry::resolve(&path) {
                            self.open_settings(section, window, cx);
                        }
                    }
                    Some(path) if crate::pages::PageId::from_web_path(&path).is_some() => {
                        if let Some(id) = crate::pages::PageId::from_web_path(&path) {
                            self.open_native(id, window, cx);
                        }
                    }
                    _ if !self.pending_links.is_empty() => {
                        for url in std::mem::take(&mut self.pending_links) {
                            self.open_launch_link(&url, window, cx);
                        }
                    }
                    // A tray row asked of the window while it signed in (`dispatch.rs`), in place of its landing.
                    _ if self.tray_ready(window, cx) => {}
                    // After a sign-in to another Gateway or organization, the window opens on its last place
                    // there (`last_place.rs`), else on New session, which takes the remembered project.
                    // A switch with the Assistant open lands on the same view of this account.
                    _ if self.land_after_switch(window, cx) => {}
                    _ if restored_primary => {}
                    _ => match land {
                        Some(last_place::Landing::LastPlace) => {
                            if !self.open_last_place(window, cx) {
                                self.start_new_session(window, cx)
                            }
                        }
                        Some(last_place::Landing::NewSession) => self.start_new_session(window, cx),
                        None => {}
                    },
                }
                // Links that came to a window opened later (`windows.rs`), once its account is known.
                for url in std::mem::take(&mut self.pending_links) {
                    self.open_launch_link(&url, window, cx);
                }
                self.account_after_sign_in(window, cx);
                // The audience labels name the organization.
                if matches!(self.view, View::Library) {
                    self.reload_library(cx);
                }
                self.measure_ready(cx);
            }
            Event::Inbox(count) => self.inbox_state.unread = count,
            Event::Notifications { request, page } => self.inbox_loaded(request, page),
            Event::NotificationMarked(item) => self.notification_marked(item),
            Event::NotificationsRead(items) => self.notifications_read(items),
            Event::DocsIndex(sections) => self.docs_index_loaded(sections),
            Event::Docs(page) => self.docs_page_loaded(page, cx),
            Event::SignedOut => {
                crate::updates::session(self.gateway.url(), None);
                self.prompts.device_notice.update(cx, |notice, cx| notice.forget(cx));
                if self.is_local() {
                    return;
                }
                if self.local_mode.signing_in {
                    self.finish_sign_in_attempt(None, window, cx);
                    return;
                }
                self.discard_private_terminals(cx);
                self.side.side_chats.clear();
                self.side.side_chat_for.clear();
                self.side.side_chat_visible = false;
                // The pictures of this sign-in's pages go with it, and the pages kept loaded.
                crate::web::WebView::clear_snapshots();
                self.drop_kept_pages();
                self.chat_skills = Default::default();
                self.chat_share = None;
                let before = std::mem::replace(&mut self.auth, Auth::SignedOut { error: None });
                self.refresh_local_choice();
                if !self.local_mode.remembered {
                    self.auth_moved(&before, cx);
                }
                // The next sign-in opens the home, as the Nexus app's does.
                crate::paths::forget_last_place();
                if !self.local_mode.opt_in.enabled()
                    && let Some(runner) = &self.runner
                {
                    runner.signed_out();
                }
                self.clear_account_services();
                self.leave_draft_identity(window, cx);
                self.clear_session(cx);
                if self.byo_entry() {
                    self.local_mode.signing_in = false;
                    self.enter_local(local_mode::Entry::SignedOut, window, cx);
                }
                // Started again on a Gateway picked at sign-in (`sign_in.rs`): go on signing in there.
                static RESUMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if std::env::args().any(|arg| arg == "--sign-in")
                    && !RESUMED.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    if self.is_local() {
                        self.sign_in_from_local(window, cx);
                    } else {
                        self.auth = Auth::Checking;
                        self.gateway.begin_device_sign_in();
                    }
                }
            }
            Event::SignInCode {
                user_code,
                link,
                expires_in,
                ..
            } => self.sign_in_code(user_code, link, expires_in, window, cx),
            Event::DeviceSignInFailed { .. } => unreachable!("device failures were checked before dispatch"),
            Event::SwitchFailed(error) => {
                self.notice = Some(format!("Couldn't switch: {error}").into());
                self.switch_failed();
                if let Some(account) = self.account_gateway() {
                    account.load_account();
                    account.list_sessions();
                }
            }
            Event::SignInFailed(error) => {
                if !self.local_mode.signing_in {
                    self.discard_private_terminals(cx);
                }
                self.finish_sign_in_attempt(Some(error), window, cx);
            }
            Event::Sessions(answer) => {
                let read = answer.is_ok();
                self.chat_sessions.edit(cx, |sessions| sessions.load_result(answer));
                if read {
                    self.measure_ready(cx);
                    self.preload_chats(cx);
                }
            }
            Event::Models(models) => {
                // Refresh the selected entry too, so a removed or disabled choice falls back to Auto.
                self.model = self
                    .model
                    .as_ref()
                    .and_then(|picked| session_picker::pickable(&models, &picked.id))
                    .cloned();
                self.models = models;
                self.capture_gateway_choices(cx);
            }
            // The chat is already open: Gateway's copy after a stream ended, for the answer's quiet line.
            Event::Opened(Ok(chat))
                if self.open_chat.head(cx).is(&chat.id)
                    && !self.chat_open.loading
                    && !self.open_chat.entries(cx).is_empty() =>
            {
                if self.chat_turns.asking.is_none()
                    && self
                        .open_chat
                        .edit_entries(cx, |entries, _| transcript::fill_meta(entries, &chat.messages))
                {
                    cx.notify();
                }
            }
            Event::Opened(Ok(chat)) if self.open_chat.head(cx).is(&chat.id) => {
                self.chat_opened(&chat);
                self.moved(&chat);
                self.open_chat.edit_head(cx, |head| head.set_archived(chat.archived));
                // Back to a chat whose messages are as they were: its built entries again, not a new build.
                if !self
                    .chat_open
                    .kept
                    .matches(&chat.id, &chat.messages, self.open_chat.entries(cx))
                {
                    let entries = match self.chat_open.kept.take(&chat.id, &chat.messages) {
                        Some(entries) => entries,
                        None => self.entries_from(chat.messages.clone(), cx),
                    };
                    self.open_chat.set_entries(entries, cx);
                    // The panel's voice calls in this chat: their cards, which Gateway does not keep.
                    chat_voice::restore_cards(self, &chat.id, cx);
                }
                self.chat_open
                    .kept
                    .shown(&chat.id, chat.messages, self.open_chat.entries(cx));
                self.chat_open.loading = false;
                self.scroll.scroll_to_bottom();
                self.measure_opened(&chat.id, window, cx);
            }
            Event::Opened(Ok(_)) => {}
            Event::Opened(Err(error)) => {
                self.chat_open.loading = false;
                self.notice = Some(error.into());
            }
            Event::Created { turn, id, title } if self.chat_turns.asking == Some(turn) => {
                let draft_owner = self.draft_owner(cx);
                self.chat_queue_named(&id);
                self.open_chat.edit_head(cx, |head| head.made(id.clone()));
                self.file_new_chat(&id);
                self.promote_chat_draft(draft_owner, cx);
                self.open_chat
                    .edit_head(cx, |head| head.set_title(title.clone().into()));
                self.chat_sessions.edit(cx, |sessions| {
                    sessions.add_first(SessionSummary {
                        id,
                        title,
                        day: Some(crate::model::today()),
                        at_ms: Some(crate::code::now_ms()),
                    })
                });
            }
            Event::Asked { turn, .. } if self.chat_turns.asking == Some(turn) => {
                self.chat_edits.edit_sent.take_if(|sent| sent.turn == turn);
                self.chat_question_stored(turn);
            }
            Event::Rewound { ask, outcome } => self.chat_rewound(ask, outcome, window, cx),
            Event::Delta { turn, .. } if self.chat_turns.asking == Some(turn) => {
                self.measure_delta(turn);
                // A spoken turn hears the answer as it streams (`session_voice.rs`).
                session_voice::follow_chat(self, cx);
                // Follow the answer only while the reader is at the bottom; scrolling up to read stays put.
                let follow = transcript::near_bottom(&self.scroll);
                if follow {
                    self.scroll.scroll_to_bottom();
                }
            }
            Event::WritingPage { turn } if self.chat_turns.asking == Some(turn) => {
                // The page opens on its own when the answer ends: start the web engine meanwhile.
                crate::web::warm();
            }
            Event::SearchingWeb { turn } if self.chat_turns.asking == Some(turn) => {}
            Event::OrgSettings(settings) => {
                crate::setup::setting_locks::set(settings.as_ref(), cx);
                if settings.is_some() {
                    self.choices.org_settings = settings;
                    self.capture_gateway_choices(cx);
                }
            }
            Event::Answered { turn, page, .. } if self.chat_turns.asking == Some(turn) => {
                // As Nexus UI: a page the answer wrote opens in the Workbench's Artifacts tab, or moves it to its new
                // version.
                if let Some(page) = &page {
                    self.open_page_block(page, true, cx);
                }
                self.chat_turns.asking = None;
                // Once, read-only: the stored message has the model, cost and tokens the stream did not carry.
                if let Some(id) = self.open_chat.head(cx).id().map(String::from) {
                    self.read_chat(id);
                }
                // Gateway orders the list by activity and may have renamed the session.
                if let Some(account) = self.account_gateway() {
                    account.list_sessions();
                    if let Some(id) = self.open_chat.head(cx).id().map(String::from) {
                        account.suggest(id);
                    }
                    // The answer's spend can bring the free start's end near.
                    account.load_pays();
                }
                self.measure_answered(turn, true, window, cx);
                self.chat_answer_ended(turn, nexus_workbench::chat_queue::Outcome::Complete, cx);
                // A spoken turn hears its answer (`session_voice.rs`).
                session_voice::follow_chat(self, cx);
            }
            Event::AnswerFailed { turn, error } if self.chat_turns.asking == Some(turn) => {
                self.chat_turns.asking = None;
                // A missing key: the answer is asked again once the key lands (`no_key.rs`).
                self.hold_chat_for_key(&error, cx);
                // A refusal can change what Nexus pays: the notice over the composer reads it again.
                if let Some(account) = self.account_gateway() {
                    account.load_pays();
                }
                self.edit_not_sent(turn, window, cx);
                self.measure_answered(turn, false, window, cx);
                self.chat_answer_ended(turn, nexus_workbench::chat_queue::Outcome::Failed, cx);
                session_voice::follow_chat(self, cx);
            }
            Event::Suggested { session, suggestion } => {
                // Only for the chat still open, and only while nothing is asked or typed.
                if self.open_chat.head(cx).is(&session) && self.chat_turns.asking.is_none() {
                    self.suggestion = Some(suggestion.into());
                }
            }
            Event::Dictation { id, event } => self.on_dictation(id, event, window, cx),
            Event::Searched { seq, results } if seq & sidebar_filter::SEQ_BIT != 0 => {
                self.filter_searched(seq, results, cx)
            }
            Event::Searched { seq, results } => self.palette_searched(seq, results, cx),
            Event::Framed(Ok(frame)) => {
                crate::measure::page_mark("framed");
                // The panel takes the Library row it came from, for its ⋯; a page refused here clears it. A page whose
                // scope the person left meanwhile waits there (`artifact_slots.rs`).
                self.page_framed(frame, window, cx);
                self.library.opening = None;
            }
            Event::Framed(Err(error)) => {
                self.artifact_failed();
                self.page_open.stop();
                let note: SharedString = format!("The artifact did not open: {error}").into();
                if self.library.opening.take().is_some() {
                    if !self.library_open_failed(note.clone()) {
                        self.library.note = Some(note);
                    }
                } else {
                    self.composer.pass_note(note, cx);
                }
            }
            Event::Library(lists) => {
                self.library_loaded(lists);
                self.share_pending_card(window, cx);
            }
            Event::ChatText(Ok(chat)) => self.chat_text_arrived(chat, cx),
            Event::ChatText(Err(error)) => {
                self.artifact_failed();
                self.library.opening = None;
                let note: SharedString = format!("The chat did not open: {error}").into();
                if !self.library_open_failed(note.clone()) {
                    self.library.note = Some(note);
                }
            }
            Event::Catalog(models) => self.models_page.models = Some(models),
            Event::Spend(spend) => {
                if let Some(spend) = spend {
                    self.org_scope.entity.update(cx, |scope, cx| scope.set_spend(spend, cx));
                }
            }
            Event::OwnBudget(own) => {
                if let Some(own) = own {
                    self.org_scope
                        .entity
                        .update(cx, |scope, cx| scope.set_own_budget(own, cx));
                }
            }
            Event::FreeStartMax(cap) => self.free_start_max = cap,
            // A failed refresh keeps a list already read.
            Event::Providers(Err(_)) if matches!(self.models_page.providers, Some(Ok(_))) => {}
            Event::Providers(providers) => self.models_page.providers = Some(providers),
            Event::NotificationSettings(channels) => self.channels_loaded(channels, cx),
            Event::MonthReport(report) => self.settings.month_report.read(report),
            Event::MonthReportSaved(report) => self.month_report_saved(report, cx),
            Event::ColourTheme(answer) => {
                theme_layout::read(self, &answer, window, cx);
                self.colour_theme_read(answer, cx);
            }
            Event::ColourThemeSaved(saved) => self.colour_theme_saved(saved, cx),
            Event::Tokens(tokens) => self.tokens_loaded(tokens),
            Event::TokenCreated(made) => self.token_created(made, window, cx),
            Event::Created { .. }
            | Event::Asked { .. }
            | Event::Delta { .. }
            | Event::WritingPage { .. }
            | Event::SearchingWeb { .. }
            | Event::Answered { .. }
            | Event::AnswerFailed { .. } => {}
        }
        if streamed {
            // A token the entries took draws the transcript already. Only one they did not take draws the main area.
            if !entries_told {
                self.notify_main(cx);
            }
            return;
        }
        self.update_code_blocker();
        // Signed in: a send held for it goes (`held_send.rs`).
        self.held_send_check(cx);
        self.sync_tray(cx);
        cx.notify();
    }

    /// Read `events` from the backend and handle each on the UI thread, until the backend or this view goes.
    fn listen(events: UnboundedReceiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let mut events = events;
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.handle(event, window, cx);
                        // Signing in or out, or the account arriving, changes the team presence's scope.
                        this.sync_team_presence(window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    /// Forget what was read from the signed-in Gateway: the account, the chats, the Inbox and the Code sessions shown.
    fn clear_session(&mut self, cx: &mut Context<Self>) {
        browser_detach::identity_changed(None, cx);
        files_detach::identity_changed(None, cx);
        commands_detach::identity_changed(None, cx);
        self.returns.clear();
        self.discard_private_terminals(cx);
        self.clear_navigation();
        self.settings.shell.positions.clear();
        self.leave_org(cx);
        // The mode and the Gateway's projects (`models/projects_mode.rs`).
        self.org_scope.projects_mode.update(cx, |mode, _| mode.forget());
        self.code_state.diff_comments.clear();
        self.replies.clear();
        self.forget_assistant();
        self.overlay.close_person_menu();
        self.code_list.cancel();
        self.code_scope = None;
        self.code_state.gateway_tree = Default::default();
        self.code_list.loaded = false;
        self.code_list.error = None;
        self.code = None;
        self.set_view(View::Chat, cx);
        self.models.clear();
        self.model = None;
        self.reset_chat(cx);
    }

    /// Who pays and what was spent belong to one organization: another one reads its own.
    pub(super) fn forget_org_pays(&mut self, cx: &mut Context<Self>) {
        self.org_scope.entity.update(cx, |scope, cx| scope.forget_pays(cx));
        self.code_form.access = None;
    }

    /// The account is another organization's: forget the old one's payer and spend, then read the new one's.
    fn org_pays_changed(&mut self, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        self.forget_org_pays(cx);
        account_gateway.load_pays();
        if let Some(runner) = &self.runner {
            runner.load_access();
        }
    }

    /// Settings' Gateway switch, with no restart (the Nexus app's `switch_gateway`): save `url` as the Gateway, keeping
    /// this one's organization for a switch back, then a new client for `url` signs in with its keychain entry, if
    /// any. Agents this build runs start through `url` from now on.
    pub(super) fn switch_gateway(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if crate::managed::locked_gateway(crate::managed::policy()).is_some() {
            return Err(crate::managed::GATEWAY_LOCKED.into());
        }
        let from = self.gateway.url().to_string();
        let target = nexus_desktop_core::settings::gateway_address(url)?;
        if target == from {
            return Ok(());
        }
        let restore = !self.is_local();
        // Store this before changing the launch address, so an interrupted switch can't restore the new
        // Gateway's saved account on restart.
        if !restore || crate::paths::gateway_restore_suppressed(&target) {
            crate::paths::set_gateway_restore_suppressed(&target, !restore)?;
        }
        let signed_in = matches!(self.auth, Auth::SignedIn);
        let (_, url) = crate::desktop_settings::update(|settings| {
            crate::desktop_settings::switch_gateway(settings, &from, signed_in, url)
        })?;
        // A Gateway picked at sign-in on a development build is read first at launch (`sign_in.rs`): keep it in step.
        if crate::paths::app_gateway_url().is_some() {
            crate::paths::save_app_gateway_url(&url);
        }
        let (gateway, events) = self.gateway.choose_gateway(&url, restore);
        // The other windows move to it too (`windows.rs`).
        crate::windows::gateway_switched(cx, window.window_handle().window_id(), gateway.clone(), restore);
        if let Some(runner) = &self.runner {
            runner.set_gateway(&url, gateway.session_client());
        }
        self.follow_gateway(gateway, events, window, cx, restore);
        Ok(())
    }

    /// Move to `gateway`, after a Gateway switch here or in another window: forget what the last one showed, and sign
    /// in with the new one's keychain entry, if any.
    pub(crate) fn follow_gateway(
        &mut self,
        gateway: Arc<dyn Backend>,
        events: UnboundedReceiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
        restore: bool,
    ) {
        self.clear_account_services();
        self.machine_source.set_gateway(gateway.url());
        crate::updates::session(gateway.url(), None);
        self.leave_draft_identity(window, cx);
        self.gateway = gateway_access::GatewayAccess::new(gateway);
        self._events = Self::listen(events, window, cx);
        if self.is_local() {
            self.sync_local_servers();
        }
        if !self.is_local() {
            self.auth = Auth::Restoring;
            self.clear_session(cx);
        }
        if restore {
            self.gateway.restore_saved_sign_in();
        } else if !self.is_local() {
            self.handle(Event::SignedOut, window, cx);
        } else if let View::Settings(section) = self.view {
            self.settings.shell.views.clear();
            self.open_settings(section, window, cx);
        }
        // Another Gateway: the team presence's scope names it, and the chat's skills are its own (`chat_skills.rs`).
        self.team_presence_changed(cx);
        self.read_chat_skills(cx);
        cx.notify();
    }

    fn clear_account_services(&self) {
        gateway_access::clear_workspace_services();
        if self.byo_entry() {
            self.machine_source.sync(&Default::default());
        }
    }

    fn sync_local_servers(&self) {
        #[cfg(test)]
        if self.local_mode.isolated {
            return;
        }
        self.machine_source.sync_device(&crate::desktop_settings::load());
    }

    /// The Nexus app's settings were saved here: the Code sessions this build runs use the new folders and prefix.
    fn settings_saved(&mut self, settings: &nexus_desktop_core::settings::Settings) {
        crate::keep_awake::configure(settings);
        self.agent = nexus_desktop_core::agent::configured(
            settings.agents_api_url.as_deref(),
            &crate::gateway::app_gateway_url(),
        );
        if let Some(account) = self.account_gateway() {
            account.sync_machines(&self.machine_source, settings);
        } else if self.is_local() {
            self.machine_source.sync_device(settings);
        } else if !self.local_mode.opt_in.enabled() {
            self.machine_source.sync(settings);
        }
        if let Some(runner) = &self.runner {
            runner.apply_settings(settings);
        }
    }

    /// The servers changed (`machines.rs`): their status, projects or a followed session's events.
    fn machines_changed(&mut self, cx: &mut Context<Self>) {
        let machines = self.machine_source.clone();
        self.servers = machines.servers();
        self.sidebar.edit(cx, |_, cx| cx.notify());
        self.cloud_event(crate::session_model::Event::Machines(machines.cloud()), cx);
        self.cloud_panel_follow(cx);
        cloud_saved::SavedStarts::go_on(self);
        cloud_saved::SavedStarts::sync(self);
        self.cloud_ui.codex_pages.open_once(&self.view, cx);
        self.refresh_code(cx);
        cx.notify();
    }

    /// The window got the focus: what the unfocused polls skipped, read now.
    fn activated(&mut self, cx: &mut Context<Self>) {
        if self.runner.is_none() {
            self.refresh_code(cx);
        }
        if let Some(account) = self.account_gateway() {
            account.load_inbox();
            if matches!(self.view, View::Inbox) {
                self.reload_inbox();
            }
        }
    }

    /// A Code session's notification was clicked (`notify.rs`): open its session, or its pull request page for a
    /// pull request change.
    pub fn open_notified(&mut self, thread_id: &str, pull: bool, window: &mut Window, cx: &mut Context<Self>) {
        if pull {
            self.open_pull(thread_id, window, cx);
        } else {
            self.open_code(thread_id, window, cx);
        }
        cx.notify();
    }

    /// Open cloud session `id` from its sidebar row. A sleeping machine stays asleep: it wakes when the person types
    /// or sends there (`cloud_view.rs`).
    pub(super) fn open_cloud_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_code(id, window, cx);
    }

    fn open_code(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.navigation_allowed() {
            return;
        }
        // A cloud session still starting here opens where its messages wait.
        if cloud_starts::CloudStarts::reopen(self, id, window, cx) {
            return;
        }
        // Gateway keeps a cloud session's history under its own id: by the other (`cs_…`) it opens with no messages.
        let key = self.session_key(id);
        let id = key.id();
        if !self.journal.restoring {
            self.returns.clear();
            self.reopen_commands(id, cx);
        }
        let _span = crate::watchdog::span("Workspace::open_code");
        if matches!(&self.view, View::Code(open) if open.id == id) {
            return;
        }
        self.visit(Place::Code(id.to_string()), cx);
        self.reset_chat(cx);
        // A cloud session not read yet (its machine sleeps) is known by the title Gateway keeps.
        let title: SharedString = self
            .session_by_id(id)
            .map(|session| session.title.clone())
            .or_else(|| {
                self.cloud_machine_of_session(id)
                    .and_then(|machine| machine.info.title.clone())
            })
            .filter(|title| !title.is_empty())
            .map(Into::into)
            .unwrap_or_else(|| "Code session".into());
        self.open_chat.edit_head(cx, |head| head.set_title(title));
        // A cloud session made here shows its first message until its machine records it.
        let view = cloud_starts::CloudStarts::made_view(self, id, window, cx)
            .unwrap_or_else(|| crate::workspace::code_view::new_code_view(id.to_string(), window, cx));
        self.set_view(View::Code(view), cx);
        self.load_diff_comments(cx);
        self.sync_draft(window, cx);
        // The session opens ready for typing, as a chat does.
        self.focus_composer(window, cx);
        self.refresh_code(cx);
        cx.notify();
    }

    /// Settings › App's Restart to update: the app's (`windows::restart_for_update`), which the tray's row runs too.
    pub(super) fn restart_for_update(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.request_update_restart(cx)
    }

    /// Settings › App's Restart now, as the Nexus app's `service_restart`: refused while Code sessions run (here or in
    /// the background service). Turned off, the service stops first, with its agents (`CodeRunner::shutdown`). Then
    /// this app starts again and this copy quits.
    pub(super) fn restart_for_service(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(runner) = &self.runner {
            runner.reserve_update_restart()?;
        }
        let exe = std::env::current_exe().map_err(|error| format!("Couldn't find this app: {error}."))?;
        if let Some(runner) = self.runner.take() {
            runner.shutdown();
        }
        std::process::Command::new(exe)
            .env(crate::services::config::RESTARTED, "1")
            .spawn()
            .map_err(|error| format!("Couldn't start Nexus again: {error}."))?;
        cx.quit();
        Ok(())
    }

    /// The sign-in methods on Nexus UI's account page, in the browser. This app signs in through the web's device
    /// approval, so the web page connects and removes Google, Apple and the email code.
    fn open_sign_in_methods(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.account_gateway() else { return };
        self.overlay.close_person_menu();
        crate::external_link::open(&nexus_desktop_core::web_url::sign_in_methods(&gateway.site_url()), cx);
        cx.notify();
    }

    fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_open() {
            window.focus(&self.focus, cx);
        } else {
            self.composer.text.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    fn pick_model(&mut self, model: Option<ModelChoice>, window: &mut Window, cx: &mut Context<Self>) {
        self.model = model;
        self.capture_gateway_choices(cx);
        self.overlay.close_launch_menu();
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Onboarding has no sidebar (`onboarding.rs`): Cmd+B (Ctrl+B) there would change, unseen, the one that returns.
        if self.onboarding.active() || self.ide_active() {
            return;
        }
        self.sidebar.open = !self.sidebar.open;
        self.sidebar.toggles += 1;
        if !self.panel {
            crate::paths::save_sidebar_open(self.sidebar.open);
        }
        cx.notify();
    }

    fn on_new_chat(&mut self, _: &NewChat, window: &mut Window, cx: &mut Context<Self>) {
        self.org_scope.board_active = false;
        self.start_new_session(window, cx);
    }

    /// Cmd+J (Ctrl+J): the Assistant, as its sidebar row. Without its row (no agent API, signed out, the panel) the
    /// key does nothing here.
    fn on_open_assistant(&mut self, _: &OpenAssistant, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel || !self.agent || !matches!(self.auth, Auth::SignedIn) {
            cx.propagate();
            return;
        }
        if let Some(board) = self.org_scope.active_board()
            && board.has_private_pane(cx)
        {
            board.toggle_nexus(window, cx);
            return;
        }
        // Over typed text in the palette, Cmd+J hands the text off, as the palette's first row.
        if self.overlay.palette().is_some() {
            let text = self.hand_off_text(cx);
            self.close_palette(window, cx);
            if let Some(text) = text {
                return self.hand_off(text, window, cx);
            }
        }
        self.open_agent(None, window, cx);
    }

    /// ⌃⌘O (Ctrl+Alt+O): open the account switcher, or close it, as the sidebar's header does.
    fn on_switch_account(&mut self, _: &SwitchAccount, _: &mut Window, cx: &mut Context<Self>) {
        if self.panel || !matches!(self.auth, Auth::SignedIn) {
            cx.propagate();
            return;
        }
        self.toggle_org_menu(cx);
    }

    /// Cmd+Shift+J (Ctrl+Shift+J): a new conversation with Nexus. Away from the Assistant's thread, the thread opens
    /// first, and the palette closes.
    fn on_new_conversation(&mut self, _: &NewConversation, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant_available() {
            cx.propagate();
            return;
        }
        if self.overlay.palette().is_some() {
            self.close_palette(window, cx);
        }
        if !matches!(self.view, View::Page(crate::pages::PageId::Agent)) {
            if !self.navigation_allowed() {
                return;
            }
            self.open_agent(None, window, cx);
        }
        self.new_assistant_conversation(window, cx);
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        if self.ide_active() {
            self.toggle_ide_explorer(window, cx);
        } else {
            self.toggle_sidebar(cx);
        }
    }

    fn on_find_chat(&mut self, _: &FindChat, window: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace_open() {
            return;
        }
        if self.overlay.palette().is_some() {
            self.close_palette(window, cx);
        } else {
            self.open_palette(window, cx);
        }
    }

    /// Esc and Tab, before the composer sees them: Esc closes the model menu or stops the answer, and Tab in an empty
    /// composer takes the suggestion. Otherwise the keys go on to the composer as usual.
    fn on_keystroke(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_none()
            && self
                .org_scope
                .active_board()
                .is_some_and(|board| board.key(keystroke, window, cx))
        {
            cx.stop_propagation();
            return;
        }
        // Esc during a session or project drag cancels it, before anything else takes the key (`session_drag.rs`,
        // `project_drag.rs`).
        if keystroke.key == "escape" && (self.cancel_session_drag(window, cx) || self.cancel_project_drag(window, cx)) {
            cx.stop_propagation();
            return;
        }
        if self.update_restart_key(keystroke, window, cx) {
            return;
        }
        if self.project_dialog_key(keystroke, window, cx) {
            return;
        }
        if self.new_bot_key(keystroke, cx) {
            return;
        }
        if self.new_project_key(keystroke, window, cx) || self.import_sheet_key(keystroke, window, cx) {
            return;
        }
        if self.artifact_picker_key(keystroke, window, cx) {
            return;
        }
        if self.language_menu_key(keystroke, window, cx) {
            return;
        }
        if self.missing_dialog_key(keystroke, window, cx) {
            return;
        }
        if self.side.side_chat_visible
            && self
                .open_side_chat()
                .is_some_and(|chat| chat.read(cx).focused(window, cx))
        {
            return;
        }
        if self.crew_map_focused(window, cx) {
            return;
        }
        if matches!(self.view, View::Settings(_)) && self.settings_keystroke(keystroke, window, cx) {
            return;
        }
        // Settings › App is recording a new global shortcut: every key is its (`prefs.rs`).
        if crate::prefs::recording() {
            return;
        }
        if self.chat_share.as_ref().is_some_and(|sheet| {
            !sheet.read(cx).closed
                && matches!(self.view, View::Chat)
                && self.open_chat.head(cx).is(&sheet.read(cx).session)
        }) {
            return;
        }
        if self.file_picker_keystroke(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.file_picker_open() {
            return;
        }
        if self.ide_selection_keystroke(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        let share_shortcut = if cfg!(target_os = "macos") {
            keystroke.modifiers.platform
        } else {
            keystroke.modifiers.control
        };
        // A chat's Share. In a Code session the key archives instead (`session_keys.rs`), as the Nexus app's Code page
        // claims its keys from the frame.
        if share_shortcut
            && matches!(self.view, View::Chat)
            && keystroke.modifiers.shift
            && !keystroke.modifiers.alt
            && keystroke.key.eq_ignore_ascii_case("s")
        {
            self.open_chat_share(window, cx);
            cx.stop_propagation();
            return;
        }
        let plain = !keystroke.modifiers.modified();
        if self.paste_as_text(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        let key = keystroke.key.as_str();
        self.note_composer_key(window, cx);
        self.prepare_slash_key(window, cx);
        // Esc in a Code session's find field closes find, not the agent's turn; Alt+C, W and R flip its toggles
        // (`code_find.rs`).
        if self.code_find_key(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        if plain && key == "escape" && self.chat_skill_dismiss(cx) {
            cx.stop_propagation();
            return;
        }
        // An image shown full size takes the keys, as a dialog: Esc closes it, ← → step (`image_viewer.rs`).
        if self.image_viewer_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        // A screenshot or a video in the Artifacts tab, with the keys: ← → step through the session's media.
        if plain && self.artifact_media_key(key, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.overlay.palette().is_some() {
            if (plain || key == "tab") && self.palette_key(key, keystroke.modifiers.shift, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        let modifiers = keystroke.modifiers;
        if !self.commands_modal_open(cx)
            && keystroke.key == "n"
            && !modifiers.shift
            && modifiers.control
            && if cfg!(target_os = "macos") {
                modifiers.platform && !modifiers.alt
            } else {
                modifiers.alt && !modifiers.platform
            }
        {
            let moved = if self.side.open && self.side_tool() == side_pane::Tool::Files {
                self.detach_files(window, cx)
            } else if self.side.open && self.side_tool() == side_pane::Tool::Terminal {
                self.detach_commands(window, cx)
            } else {
                self.detach_browser(window, cx)
            };
            if let Err(error) = moved {
                self.composer.pass_note(error, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The terminal's keys are the shell's: Esc there does not stop the agent.
        if self.side_terminal_focused(window, cx) {
            return;
        }
        if self.on_filter_keystroke(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        // A transient drawer closes and returns the keys to the composer.
        if plain
            && key == "escape"
            && self.side.open
            && self.side.layout.drawer
            && !self.agent_panel_focused(window, cx)
            && !self.side.maximized
            && !self.page_focused(window, cx)
        {
            self.close_side_drawer(window, cx);
            cx.stop_propagation();
            return;
        }
        // Esc puts a maximized Workbench back beside the session. A page with the keys has its own Esc: a canvas says
        // when it has nothing to clear, and that leaves full view (`page_canvas.rs`).
        if plain && key == "escape" && self.side.open && self.side.maximized && !self.page_focused(window, cx) {
            self.toggle_maximize_side(window, cx);
            cx.stop_propagation();
            return;
        }
        // Mod+Backspace in the empty message box deletes the session, as the Nexus app's (`emptyBox`); with text in it,
        // or in another box, the key deletes text.
        if self.composer.state(cx).empty
            && self.on_code_screen()
            && self.composer.text.focus_handle(cx).is_focused(window)
            && crate::key_bindings::pressed("delete-session", keystroke)
        {
            self.on_delete_session(&session_keys::DeleteSession, window, cx);
            cx.stop_propagation();
            return;
        }
        // Esc in a sub-agent's view goes back to the conversation; it never stops the lead (`agent_view.rs`).
        if plain && key == "escape" && self.agent_view_open() {
            self.close_agent_view(cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+1 to Ctrl+9 (Cmd on macOS) in the new session's model menu: the pinned model at that place, as the
        // menu's hints show. Elsewhere the keys jump to a session, as the Nexus app's (`session_keys.rs`).
        let only_shortcut = if cfg!(target_os = "macos") {
            keystroke.modifiers.platform && !keystroke.modifiers.control
        } else {
            keystroke.modifiers.control && !keystroke.modifiers.platform
        } && !keystroke.modifiers.alt
            && !keystroke.modifiers.shift;
        let new_session_panel = matches!(self.view, View::NewCode | View::Chat)
            && self.overlay.launch_menu() == Some(new_code::LaunchMenu::Model);
        let digit = key.parse::<usize>().ok().filter(|_| key.len() == 1);
        if only_shortcut
            && new_session_panel
            && let Some(place) = digit.filter(|digit| (1..=9).contains(digit))
            && self.pick_favorite(place - 1, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        // Mod+Enter pins or unpins the highlighted model. An open session's panel has no pin.
        if only_shortcut && new_session_panel && key == "enter" && self.session_pick().is_none() {
            if let Some(row) = self.launch_rows(cx).get(self.composer.state(cx).picker.cursor).cloned() {
                self.toggle_pin(&row, cx);
            }
            cx.stop_propagation();
            return;
        }
        // While the panel's search is empty, 0 picks Auto and 1 to 9 the pinned models. Once something is typed, a
        // digit is search text ("5.5").
        if plain
            && new_session_panel
            && self.composer.state(cx).picker.query.trim().is_empty()
            && let Some(digit) = digit
        {
            if digit == 0 {
                self.pick_auto_key(window, cx);
            } else {
                self.pick_favorite(digit - 1, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // The project menu's search: Up, Down and Enter move through its rows, Tab and Shift+Tab cycle the scope, and
        // Esc clears the search (an empty one's Esc closes the menu below).
        let shift_only = keystroke.modifiers.shift
            && !keystroke.modifiers.control
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.alt;
        if (plain || (key == "tab" && shift_only))
            && self.overlay.launch_menu() == Some(new_code::LaunchMenu::Project)
            && self.repo_search().read(cx).focus_handle(cx).is_focused(window)
            && self.project_menu_key(key, keystroke.modifiers.shift, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        let session_picker = self.dock_menu_is(code_dock::Menu::Model);
        let launch_model = self.overlay.launch_menu() == Some(new_code::LaunchMenu::Model);
        let local_picker =
            launch_model && self.is_local() && self.window_handle.window_id() == window.window_handle().window_id();
        if local_picker && key == "tab" && (plain || shift_only) {
            if shift_only {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
            return;
        }
        if (launch_model || session_picker) && plain {
            if local_picker
                && key == "enter"
                && !self
                    .composer
                    .state(cx)
                    .picker
                    .search
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                return; // Enter activates the focused local provider or model.
            }
            self.sync_model_rows(cx);
            let panel = self.launch_panel(cx);
            let rows = panel.rows;
            // The agents that can't run here follow the models: the fold, then each agent while it is open. A calm
            // panel ends with "More models" instead.
            let missing = self.missing_panel_rows(cx);
            let count = rows.len() + missing.len() + usize::from(panel.calm);
            match key {
                "up" | "down" => {
                    let next = picker_navigation::step(self.composer.state(cx).picker.cursor, count, key == "down");
                    self.composer.edit(cx, |composer, _| composer.picker.cursor = next);
                    self.reveal_model_cursor(cx);
                }
                "right" if panel.calm && self.cursor_on_all_models(cx) => self.browse_all_models(cx),
                "enter" if panel.calm && self.cursor_on_all_models(cx) => self.browse_all_models(cx),
                "enter" => {
                    if let Some(row) = rows.get(self.composer.state(cx).picker.cursor).cloned() {
                        self.pick_model_row(row, window, cx);
                    } else if let Some(row) = self.missing_at_cursor(rows.len(), &missing, cx) {
                        self.pick_missing_row(row, window, cx);
                    }
                }
                "escape" => {
                    self.dismiss_code_model_menu(window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The prompt stash's menu (`stash.rs`): Up, Down, Enter, Esc, and Delete (or Mod+Backspace) deletes.
        if self.overlay.stash_menu() {
            let secondary = if cfg!(target_os = "macos") {
                keystroke.modifiers.platform
            } else {
                keystroke.modifiers.control
            };
            let took = match key {
                "up" if plain => self.stash_move(false, cx),
                "down" if plain => self.stash_move(true, cx),
                "enter" if plain => self.stash_pick_active(window, cx),
                "delete" if plain => self.stash_delete_active(cx),
                "backspace" if secondary => self.stash_delete_active(cx),
                "escape" if plain => {
                    self.focus_composer(window, cx);
                    self.stash_dismiss(cx)
                }
                _ => false,
            };
            if took {
                cx.stop_propagation();
                return;
            }
        }
        if plain && key == "escape" {
            // The set-up dialog minimizes while it clones, else closes (`project_clone_here.rs`).
            if project_clone_here::CloneHere::escape(self, cx) {
                cx.stop_propagation();
                return;
            }
            // Esc shuts whatever overlay or title field is open, and then leaves Settings. It never reaches a running
            // turn's Stop or an approval's Deny while one is open (`escape_tests.rs`).
            if self.escape_overlay(window, cx) {
                cx.stop_propagation();
                return;
            }
            // Then the pull request form under the top bar, as before it became a separate slot.
            if self.pr_form.take().is_some() {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if let Some(open) = self.rename.take() {
                if open.target.is_row() {
                    self.restore_session_anchor(window, cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            // A section's name being edited keeps its old one; a new section still empty goes away.
            if self.finish_section_rename(true, cx) {
                cx.stop_propagation();
                return;
            }
            if matches!(self.view, View::Settings(_)) {
                if !self.settings.shell.query.read(cx).value().is_empty() {
                    self.settings
                        .shell
                        .query
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    self.settings.shell.query_text.clear();
                    self.settings.shell.searching = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                self.back_to_app(window, cx);
                cx.stop_propagation();
                return;
            }
            if let View::Pull(page) = &self.view {
                let (thread_id, escape) = page
                    .clone()
                    .update(cx, |page, cx| (page.thread_id().to_string(), page.escape(window, cx)));
                match escape {
                    crate::pages::pull_request::Escape::Pass => {}
                    crate::pages::pull_request::Escape::Handled => {
                        cx.stop_propagation();
                        return;
                    }
                    crate::pages::pull_request::Escape::Back => {
                        self.open_code(&thread_id, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
            }
        }
        match key {
            "escape" if self.overlay.person_menu() || self.overlay.mic_menu() => {
                self.overlay.close_person_menu();
                self.close_mic_menu();
                cx.stop_propagation();
                cx.notify();
            }
            // Esc closes Rewind's confirmation, as the Nexus app's popover (the editor takes its own Esc).
            "escape"
                if self
                    .chat_edits
                    .rewind
                    .as_ref()
                    .is_some_and(|open| open.editor.is_none()) =>
            {
                self.cancel_chat_rewind(window, cx);
                cx.stop_propagation();
            }
            "escape" if self.dictation.busy() => {
                self.stop_dictation(cx);
                cx.stop_propagation();
            }
            "escape" if plain && self.agent_panel_focused(window, cx) => {
                self.back_to_agents(window, cx);
                cx.stop_propagation();
            }
            _ if self.first_connection_key(keystroke, window, cx) => {
                cx.stop_propagation();
            }
            // Menus and dictation keep their Esc before a tool approval can deny (`approval_keys.rs`).
            _ if plain && self.approval_key(key, window, cx) => {
                cx.stop_propagation();
            }
            // A question's number keys, Enter and arrows, when no text field has the keys (`code_dock.rs`).
            _ if plain && self.question_key(key, window, cx) => {
                cx.stop_propagation();
            }
            // Esc in the panel during a voice call ends the call, never the panel: the next Esc closes it. With the
            // focus in the pane, the pane's own Esc does it (in its Type box, Esc closes the box) (`chat_voice.rs`).
            "escape" if self.panel && plain && chat_voice::pane(self, cx).is_some() => {
                if !chat_voice::pane_focused(self, window, cx) {
                    chat_voice::end(self, window, cx);
                    cx.stop_propagation();
                }
            }
            "escape" if self.esc_stops_turn() => {
                self.stop(window, cx);
                cx.stop_propagation();
            }
            // Esc in the panel's Settings goes back to the chat.
            "escape" if self.panel && plain && self.panel_settings.is_some() => {
                self.close_panel_settings(window, cx);
                cx.stop_propagation();
            }
            // Esc with nothing else to shut closes the panel.
            "escape" if self.panel && plain => {
                crate::panel::hide_later(cx);
                cx.stop_propagation();
            }
            // Cmd+, (Ctrl+, elsewhere) opens the panel's Settings.
            "," if self.panel && only_shortcut => {
                self.open_panel_settings(window, cx);
                cx.stop_propagation();
            }
            // Cmd+Enter (Ctrl+Enter elsewhere) continues the panel's chat in the app window.
            "enter" if self.panel && only_shortcut => {
                self.open_in_app(cx);
                cx.stop_propagation();
            }
            "tab"
                if plain && self.composer.state(cx).empty && self.composer.text.focus_handle(cx).is_focused(window) =>
            {
                if let Some(suggestion) = self.suggestion.take() {
                    self.composer.text.update(cx, |state, cx| {
                        state.set_value(suggestion.clone(), window, cx);
                        state.focus(window, cx);
                    });
                    self.composer.edit(cx, |composer, _| composer.empty = false);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// The window head in two parts: over the sidebar, in its tone, the sidebar toggle, search and back and forward;
    /// over the main pane, its title. On macOS the head starts with an empty slot where the OS draws the traffic
    /// lights; on Windows and Linux the window controls sit at the bar's right end (GPUI Kit's `TitleBar`). With the
    /// sidebar shut, the bar also carries New session and Inbox, at the same x as the sidebar's head.
    ///
    /// With the Workbench docked, the bar is three column heads on one line: the sidebar's, the session's, and the
    /// Workbench's tab strip (`side_head`), each over its own column, with the dividers running up to the window's top
    /// edge, as in Cursor. Maximized (`side_maximized`), the Workbench's head takes the session's place.
    fn render_title_bar(
        &self,
        side_head: Option<AnyElement>,
        side_maximized: bool,
        show_navigation: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // GPUI Kit's bar pads its content for the window controls (80 on macOS, 12 elsewhere); the head reaches back
        // over that padding and sets its own: the traffic-light slot on macOS, the sidebar's icon column elsewhere.
        let kit_inset = if cfg!(target_os = "macos") { 80. } else { 12. };
        let ide = self.ide_active();
        let open = self.sidebar.open && !ide;
        // Inside the sidebar card, the head starts and ends `frost::INSET` further in.
        let card = if open && show_navigation {
            crate::frost::INSET
        } else {
            0.
        };
        let lead = 10.
            + card
            + if cfg!(target_os = "macos") {
                crate::tokens::TRAFFIC_LIGHTS + 2.
            } else {
                0.
            };
        let head = h_flex()
            .relative()
            .h_full()
            .flex_none()
            .ml(px(-kit_inset))
            .pl(px(lead))
            .gap(px(2.))
            .when(open && show_navigation, |head| {
                // Forward's icon ends 10 px in from the card's right edge (`sidebar_card`, under the head).
                head.w(px(self.sidebar_width() + crate::frost::GUTTER))
                    .pr(px(10. + crate::frost::INSET))
            })
            .when(!open, |head| head.pr(px(8.)))
            .when(show_navigation, |head| {
                head.children(self.render_ide_explorer_toggle(palette, cx))
                    .when(!ide, |head| {
                        let name = if open { "Hide sidebar" } else { "Show sidebar" };
                        head.child(
                            bar_button("toggle-sidebar", Lucide::PanelLeft, palette)
                                .tip_icon_with(name, move |window, cx| {
                                    Tooltip::new(name).action(&ToggleSidebar, None).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                        )
                    })
                    .child(
                        bar_button("search", Lucide::Search, palette)
                            .when(!self.overlay.palette().is_some(), |button| {
                                button.tip_icon_with("Search", |window, cx| {
                                    Tooltip::new("Search").action(&FindChat, None).build(window, cx)
                                })
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
                    )
                    .when(!open, |head| {
                        head.child(
                            bar_button("title-new-chat", Lucide::SquarePen, palette)
                                .tip_icon_with("New session", |window, cx| {
                                    Tooltip::new("New session").action(&NewChat, None).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| this.start_new_session(window, cx))),
                        )
                        .child(self.render_inbox_button(palette, cx))
                        // 8 before Back: a 4 spacer between the two 2 gaps.
                        .child(div().w(px(4.)).flex_none())
                    })
                    .when(open, |head| head.child(div().flex_1()))
                    .child(
                        nav_button("back", Lucide::ArrowLeft, self.journal.can_go_back(), palette)
                            .aria_label("Back")
                            .on_click(cx.listener(|this, _, window, cx| this.go(-1, window, cx))),
                    )
                    .child(
                        nav_button("forward", Lucide::ArrowRight, self.journal.can_go_forward(), palette)
                            .aria_label("Forward")
                            .on_click(cx.listener(|this, _, window, cx| this.go(1, window, cx))),
                    )
            });
        // Every head is 44 (`tokens::HEAD`); GPUI Kit's is 34. No border on the bar: GPUI Kit's bottom border cut across
        // the sidebar's tone. The rule under the session and the Workbench is `under_head`'s, beside the sidebar card.
        // The head is art-free: a screen's art starts under it.
        // It starts `frost::INSET` below the window's top, as the sidebar card does, and is clear: the window's ground
        // and the card show under it.
        TitleBar::new()
            .h(px(crate::tokens::HEAD + crate::frost::INSET))
            .pt(px(crate::frost::INSET))
            .border_b_0()
            .bg(transparent_black())
            .child(
                without_text_selection(h_flex().id("title-bar-content"))
                    .debug_selector(|| "title-bar-content".into())
                    // GPUI Kit's bar never shrinks below its content's width, so a crowded title ran past the window's
                    // edge. A zero basis that grows takes the bar's width, not its content's (`title_fit.rs`).
                    .h_full()
                    .w(px(0.))
                    .min_w(px(0.))
                    .flex_grow(1.)
                    // A double click follows the desktop's setting (`title_bar.rs`), before GPUI Kit's bar maximizes.
                    // Controls and the title's rename stop the click first.
                    .when(crate::title_bar::HANDLED_HERE, |bar| {
                        bar.on_click(cx.listener(|_, event: &ClickEvent, window, cx| {
                            if event.click_count() == 2 {
                                cx.stop_propagation();
                                crate::title_bar::double_click(event.position(), window, cx);
                            }
                        }))
                    })
                    .child(head)
                    .when(show_navigation, |bar| {
                        if let Some(board) = self.org_scope.active_board() {
                            return bar.child(board.heading());
                        }
                        // The session's head holds the Workbench's open button while it is closed. The Workbench's
                        // head holds the close button when it is open.
                        // The title is a cached view of its own (`title_bar.rs`): typing in the composer leaves it as
                        // it was drawn. Maximized, there is no title: its empty column would split the bar with the
                        // Workbench's head.
                        bar.when(!side_maximized, |bar| {
                            bar.child(self.title_bar.clone().cached(title_bar::TitleBar::style()))
                        })
                        .children(self.render_ide_toggle(palette, cx))
                        .children(self.render_bottom_panel_toggle(palette, cx))
                        .children(self.render_ide_terminal_toggle(palette, cx))
                        .children(self.render_ide_chat_toggle(palette, cx))
                        .children(
                            (!self.workbench_hidden())
                                .then(|| self.render_side_toggle(palette, cx))
                                .flatten(),
                        )
                        .children(side_head)
                    }),
            )
    }

    /// The session's title, as the title bar's view draws it (`title_bar.rs`): the Code session's top bar, the
    /// Assistant's title, "Team sessions", or the chat's title.
    fn render_session_title(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match &self.view {
            View::Code(view) => self.render_code_title(&view.id, palette, cx).into_any_element(),
            View::TeamSessions => div().flex_1().child("Team sessions").into_any_element(),
            // The thread's empty title with ⋯ (`assistant_title.rs`).
            View::Page(id) if self.assistant_titled(*id) => self.render_assistant_title(palette, cx).into_any_element(),
            _ => self.render_chat_title(palette, cx).into_any_element(),
        }
    }

    /// Draw the session's title again, for a change it shows that did not notify the Workspace (`title_bar.rs`).
    pub(super) fn notify_title(&self, cx: &mut Context<Self>) {
        self.title_bar.update(cx, |_, cx| cx.notify());
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _timed = crate::measure::renders::workspace();
        // GPUI draws the Workspace on every frame where anything in the window changed. What it derives from its own
        // state is brought up to date only when that state or the window changed (`render_sync.rs`).
        self.code_state.card_input.begin_draw(window);
        let due = self.render_sync.due(window.is_refreshing());
        if due {
            crate::measure::renders::workspace_synced();
        }
        let _span = crate::watchdog::span("Workspace::render");
        if self.panel {
            if due {
                self.sync_chat_column(window, cx);
            }
            return div()
                .id("panel-text-menu")
                .size_full()
                .capture_action(|_: &gpui_kit::base::input::Copy, _, cx| crate::ui::clipboard::cancel(cx))
                .child(usage::listener(self.panel, &self.view, window))
                .child(crate::selection::release_ends_selection())
                .child(self.render_panel(window, cx))
                .context_menu(message_text::selection_menu)
                .into_any_element();
        }
        let palette = Palette::for_choice(self.theme, window.appearance());
        let look = crate::frost::Look::now(&palette);
        // The window's wash and the pane's veil leave out the strip a Code session's transcript paints itself (`foot_fade.rs`); the dock
        // marks it again as this frame lays out.
        foot_fade::clear(window);
        // Every window sets it as it draws (the panel sets its own), so a page drawing after this reads this window's.
        cx.set_global(crate::pages::Theme(palette));
        if due {
            apply_kit_theme(Palette::is_dark(self.theme, window.appearance()), window, cx);
        }
        // A pending return waits on its source window and store, which change without notifying this one. Each
        // notifies when it lands.
        if self.returns.pending() {
            self.sync_browser_return(window, cx);
            self.sync_files_return(window, cx);
            self.sync_commands_return(window, cx);
        }
        // Also follows registries and parked pages outside the Workspace, which change without notifying it: those steps
        // run on every frame, the ones that follow the screen only when `due` (`follow_side`).
        self.follow_side(due, window, cx);
        if due {
            self.sync_chat_column(window, cx);
            self.sync_title_fit(window, cx);
        }
        // The Workbench opening, closing or giving back the room changes the transcript's width, and so its height: one
        // read to its end stays at its end.
        let side_layout = (self.side.open, self.side.maximized);
        if side_layout != self.render_sync.side_layout {
            self.render_sync.side_layout = side_layout;
            if transcript::near_bottom(&self.scroll) {
                self.scroll.scroll_to_bottom();
            }
        }
        // Files dragged out of the window, or dropped: the composer's drop outline goes.
        if self.file_drag && !cx.has_active_drag() {
            self.show_file_drag(false, cx);
        }
        let focused = self.composer.text.focus_handle(cx).is_focused(window);
        self.composer.edit(cx, |composer, _| composer.focused = focused);
        if due {
            self.sync_backdrop_motion(palette, window, cx);
        }
        // The motion runs on a screen without a Workbench too, so a pane closed there has settled when the person
        // leaves, and does not slide out then.
        let side_frame = self
            .sync_side_motion(cx)
            .filter(|_| !self.workbench_hidden() && !self.ide_places_workbench_tool());
        // The Workbench, and its head for the title bar when it is docked or maximized.
        let onboarding = matches!(self.auth, Auth::SignedIn) && self.onboarding.active();
        let show_navigation = self.workspace_open() && !onboarding;
        let board = show_navigation && self.org_scope.active_board().is_some();
        let board_workspace = show_navigation && channels::ChannelsOpen::available(self, cx);
        let (side_pane, side_head) = if show_navigation && !board {
            self.render_side_pane(side_frame, palette, window, cx)
                .map_or((None, None), |(pane, head)| (Some(pane), head))
        } else {
            (None, None)
        };
        let side_maximized = side_frame.is_some_and(|frame| frame.expanded_at_rest());
        let ide = self.ide_active();
        // The bottom panel spans under the session and the Workbench; the IDE draws its own under its files.
        let bottom = if ide || onboarding || !show_navigation || board {
            None
        } else {
            self.render_bottom_panel(palette, window, cx)
        };
        let bottom_maximized = self.bottom_maximized();
        let mut shows_center = false;
        let body = match self.auth {
            // First-run onboarding, in place of the workspace (`onboarding.rs`).
            Auth::SignedIn if onboarding => self.render_onboarding(palette, window, cx),
            Auth::SignedIn if board => h_flex()
                .size_full()
                .child(self.render_sidebar(cx))
                .children(self.org_scope.active_board().map(channels::ChannelsOpen::element))
                .into_any_element(),
            Auth::SignedIn | Auth::Local if ide => h_flex()
                .size_full()
                .child(self.render_ide(palette, window, side_pane, side_maximized, cx))
                .into_any_element(),
            // The Workbench maximized: in place of the session and its composer. While it grows, shrinks or leaves,
            // the session stays beside it and gives way frame by frame.
            Auth::SignedIn | Auth::Local if side_maximized => h_flex()
                .relative()
                .size_full()
                .child(self.render_sidebar(cx))
                .child(with_bottom_panel(
                    palette,
                    side_pane.into_iter().collect(),
                    bottom,
                    bottom_maximized,
                ))
                .into_any_element(),
            Auth::SignedIn | Auth::Local => {
                shows_center = self.panes.is_some() && !(bottom_maximized && bottom.is_some());
                let landing = self.onboarding.landing();
                // The main area is a cached view (`pane.rs`): a page's frame does not lay it out again. After
                // onboarding it rises in once, as the sidebar opens (`onboarding.rs`).
                let main = onboarding::land(
                    landing,
                    div()
                        .relative()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .children(self.panes.as_ref().map(|center| {
                            // A chat's or a Code session's transcript is a cached pane of its own (`pane.rs`), and
                            // GPUI draws again every cached view inside one it draws again: there, the main area
                            // is not cached, so a caret blink keeps the transcript and draws only the composer.
                            if matches!(self.view, View::Chat | View::Code(_)) {
                                return center.clone().into_any_element();
                            }
                            let mut style = StyleRefinement::default();
                            style.size.width = Some(relative(1.).into());
                            style.size.height = Some(relative(1.).into());
                            center.clone().cached(style).into_any_element()
                        }))
                        // The closed Workbench's tools, over the session's right gutter.
                        .children(self.render_workbench_overview(palette, window, cx)),
                );
                h_flex()
                    .relative()
                    .size_full()
                    .child(self.render_sidebar(cx))
                    .child(with_bottom_panel(
                        palette,
                        std::iter::once(main.into_any_element()).chain(side_pane).collect(),
                        bottom,
                        bottom_maximized,
                    ))
                    .into_any_element()
            }
            Auth::Restoring => self.render_startup_shell(palette),
            _ => self.render_signed_out(palette, cx),
        };
        if !shows_center {
            self.hide_cards();
        }
        v_flex()
            .id("workspace")
            .key_context("Workspace")
            .relative()
            .track_focus(&self.focus)
            .capture_action(|_: &gpui_kit::base::input::Copy, _, cx| crate::ui::clipboard::cancel(cx))
            .on_action(cx.listener(Self::on_new_chat))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_find_chat))
            .on_action(cx.listener(Self::on_find_in_chat))
            .on_action(cx.listener(Self::on_find_next))
            .on_action(cx.listener(Self::on_find_previous))
            .on_action(cx.listener(Self::on_stash_prompt))
            .on_action(cx.listener(Self::on_toggle_side_pane))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_maximize_terminal))
            .on_action(cx.listener(Self::on_reset_layout))
            .on_action(cx.listener(Self::on_toggle_chat_browser))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_toggle_maximize_workbench))
            .on_action(cx.listener(Self::on_toggle_page_full_view))
            .on_action(cx.listener(Self::on_toggle_page_comment_mode))
            .on_action(cx.listener(Self::on_side_tool_1))
            .on_action(cx.listener(Self::on_side_tool_2))
            .on_action(cx.listener(Self::on_side_tool_3))
            .on_action(cx.listener(Self::on_side_tool_4))
            .on_action(cx.listener(Self::on_side_tool_5))
            .on_action(cx.listener(Self::on_side_tool_6))
            .on_action(cx.listener(Self::on_side_tool_7))
            .map(|root| self.session_key_actions(root, cx))
            .capture_key_up(cx.listener(|this, event, _, _| this.code_state.card_input.release(event)))
            .on_key_down(cx.listener(Self::on_command_key))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                // Right after a switch with the Assistant open, ⌘[ switches back.
                if !this.switch_back(window, cx) {
                    this.go(-1, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &GoForward, window, cx| this.go(1, window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings_from_keys(window, cx)))
            .on_action(cx.listener(Self::on_open_assistant))
            .on_action(cx.listener(Self::on_ask_about_nexus))
            .on_action(cx.listener(Self::on_switch_account))
            .on_action(cx.listener(Self::on_new_conversation))
            // The mouse's back and forward buttons (X11's buttons 8 and 9, Wayland's BTN_SIDE and BTN_EXTRA), as in a
            // browser. The session browser takes them first for its page (`side/browser`).
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.go(-1, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.go(1, window, cx)),
            )
            // Files dragged from a file manager: anywhere on the window, they attach to the composer on screen, as
            // in the Nexus app. A terminal takes a drop on itself first and types the paths.
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                let shown = this.composer_shown() || this.side_chat_takes_drop();
                this.show_file_drag(shown, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.show_file_drag(false, cx);
                if this.side_chat_takes_drop()
                    && let Some(chat) = this.open_side_chat()
                {
                    chat.update(cx, |chat, cx| chat.attach_paths(paths.paths().to_vec(), cx));
                } else {
                    this.attach_paths(paths.paths().to_vec(), cx);
                }
            }))
            .size_full()
            .text_color(palette.foreground)
            // The window's wash (`frost.rs`). Off onboarding, the veil over all of it but the sidebar card, then the card.
            // First-run setup keeps its own layout: no card hole, no backdrop, no card.
            .child(crate::frost::ground(look, |window, paint| {
                foot_fade::paint_ground(window, paint)
            }))
            .when(!onboarding, |root| {
                root.when(!ide, |root| root.children(self.render_pane_ground(look)))
                    .child(self.render_backdrop_layer(palette, cx))
                    .when(board, |root| {
                        let solid = palette.solid();
                        root.child(div().absolute().inset_0().bg(if solid.dark {
                            solid.background
                        } else {
                            solid.raised
                        }))
                    })
                    .when(!ide && !board_workspace, |root| {
                        root.children(self.render_sidebar_card(look))
                    })
                    .when(!ide && board_workspace, |root| {
                        root.children(self.render_board_sidebar_ground(palette))
                    })
            })
            .child(usage::listener(self.panel, &self.view, window))
            .child(crate::selection::release_ends_selection())
            .child(self.render_title_bar(side_head, side_maximized && !ide, show_navigation, palette, cx))
            .children(self.render_offline_strip(palette))
            .child(div().flex_1().min_h(px(0.)).child(body))
            .when(
                self.overlay.person_menu() || self.overlay.attach_menu() || self.overlay.mic_menu(),
                |root| {
                    // Under the open menu, over everything else: a click anywhere outside the menu closes it, the
                    // menu's own button included, which would otherwise close and reopen it.
                    root.child(
                        deferred(
                            div()
                                .id("menu-backdrop")
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .occlude()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _window, cx| {
                                        this.overlay.close_person_menu();
                                        this.overlay.close_attach_menu();
                                        this.close_mic_menu();
                                        cx.notify();
                                    }),
                                ),
                        )
                        .with_priority(0),
                    )
                },
            )
            .children(
                self.overlay
                    .palette()
                    .map(|open| deferred(open.entity.clone()).with_priority(2)),
            )
            .children(self.render_update_toast(palette, cx))
            .children(self.render_revoked_notice(palette, cx))
            .children(
                (!self.panel && !self.prompts.revoked_notice.shown() && self.prompts.device_notice.read(cx).showing())
                    .then(|| self.prompts.device_notice.clone()),
            )
            .children(
                self.account_gateway()
                    .is_some()
                    .then(|| self.render_update_recovery(palette, cx))
                    .flatten(),
            )
            .children(self.render_update_restart(palette, cx))
            .child(self.prompts.restart_prompt.clone())
            .child(self.notices.clone())
            .children(self.render_file_picker())
            .child(self.prompts.crash_prompt.clone())
            .child(self.prompts.usage_prompt.clone())
            .child(self.prompts.remote_control_prompt.clone())
            .children(self.render_link_menu())
            .children(self.render_feedback())
            .children(self.render_new_bot())
            .children(self.render_project_dialog())
            .children(self.groups.new_project.as_ref().map(|(dialog, _)| dialog.clone()))
            .children(self.groups.import_sheet.as_ref().map(|(sheet, _)| sheet.clone()))
            .children(project_clone_here::CloneHere::render(self))
            .children(gateway_project_delete::GatewayDelete::render(self, palette, window, cx))
            .children(self.render_missing_dialog(palette, cx))
            .children(self.render_chat_share(cx))
            .children(self.render_library_dialog(cx))
            .children(self.render_artifact_picker(palette, cx))
            .children(self.render_session_share(palette, cx))
            .child(self.prompts.outside_prompt.clone())
            .children(
                self.render_image_viewer(palette, window, cx)
                    .map(|viewer| deferred(viewer).with_priority(3)),
            )
            .context_menu(message_text::selection_menu)
            .into_any_element()
    }
}

impl Workspace {
    /// The main area: the chat, a Code session, or the library.
    pub(super) fn render_center(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.connection_open() {
            return self.render_first_connection(palette, cx);
        }
        if let Some(page) = self.render_project_page(cx) {
            return page;
        }
        self.refresh_code_find(cx);
        self.refresh_code_jump(cx);
        if matches!(self.view, View::NewCode | View::Code(_))
            && let Some(blocker) = self.render_code_handoff(palette, cx)
        {
            return blocker;
        }
        match &self.view {
            View::Chat => {
                let chat = self.render_chat(palette, cx).into_any_element();
                // A voice call's pane beside the chat (`session_voice.rs`).
                session_voice::beside(self, chat, window, palette, cx)
            }
            View::Code(view) if self.agent_view_open() => self.render_agent_view(view, palette, cx),
            View::Code(view) => {
                let session = self.render_code(view, palette, cx);
                // A voice call's pane beside the session (`session_voice.rs`).
                session_voice::beside(self, session, window, palette, cx)
            }
            View::NewCode => {
                let home = self.render_new_code(palette, cx).into_any_element();
                // A voice call opened here, before its session exists (`session_voice.rs`).
                session_voice::beside(self, home, window, palette, cx)
            }
            View::Inbox => self.render_inbox(palette, cx).into_any_element(),
            View::Docs => self.render_docs(palette, cx).into_any_element(),
            View::Issues => self.render_issues(palette, cx).into_any_element(),
            View::TeamSessions => self.render_team_sessions(palette, cx),
            View::Library => {
                let sidebar = if self.sidebar.open { self.sidebar_room() } else { 0. };
                // The Workbench beside it takes its own width; as a drawer it floats over the library instead.
                let side = self.side_room(window);
                let width = f32::from(window.viewport_size().width) - sidebar - side;
                if self.library_reading() {
                    // A row opened from the list fills the main view, in place of the list.
                    self.render_library_reader(width, palette, cx)
                } else {
                    self.render_library(width, palette, false, cx).into_any_element()
                }
            }
            View::Settings(section) => {
                let section = *section;
                self.render_settings(section, palette, window, cx).into_any_element()
            }
            View::Models => self.render_models(palette, cx).into_any_element(),
            View::Pull(page) => div().size_full().child(page.clone()).into_any_element(),
            View::Resources(page) => div().size_full().child(page.clone()).into_any_element(),
            View::Bot(page) => div().size_full().child(page.clone()).into_any_element(),
            View::Page(_) => match &self.native_page {
                // The Assistant's views, under the strip that moves between them; the thread without it (`assistant.rs`).
                Some((id, view)) if self.assistant_strip(*id) => self.render_assistant(*id, view.clone(), palette, cx),
                Some((_, view)) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
        }
    }
}

pub(crate) use crate::ui::buttons::{disclosure, glyph, status_glyph};

/// Back or forward: faint, and inert, when there is nowhere to go.
fn nav_button(id: &'static str, icon: Lucide, enabled: bool, palette: Palette) -> Stateful<Div> {
    if enabled {
        bar_button(id, icon, palette)
    } else {
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .child(glyph(icon, palette.icon).size(px(16.)).opacity(0.4))
    }
    .debug_selector(move || id.into())
}

impl Workspace {
    /// Inbox in the collapsed bar: with unread items, a 6px dot at the slot's corner in the Needs-you look.
    fn render_inbox_button(&self, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let unread = self.inbox_state.unread;
        let label = if unread > 0 {
            format!("Inbox  {unread} unread")
        } else {
            "Inbox".to_string()
        };
        bar_button("title-inbox", Lucide::Inbox, palette)
            .relative()
            .tip_icon(label)
            .when(unread > 0, |button| {
                button.child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .right(px(1.))
                        .size(px(9.))
                        .rounded_full()
                        .border(px(1.5))
                        .border_color(palette.background)
                        .bg(palette.primary),
                )
            })
            .on_click(cx.listener(|this, _, window, cx| this.open_inbox(window, cx)))
    }
}

/// The border line between two panes, full height and layout-neutral: place it with `left_0` or `right`.
pub(super) fn hairline(palette: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(crate::tokens::HAIRLINE))
        .bg(palette.border)
}

/// The columns under the window's head, beside the sidebar card: the session and the Workbench. One hairline runs along
/// their top, under both column heads, and meets the divider between them, which starts under it.
pub(super) fn under_head(palette: Palette) -> Div {
    h_flex()
        .relative()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .debug_selector(|| "under-head".into())
        .border_t(px(crate::tokens::HAIRLINE))
        .border_color(palette.border)
}

/// [`under_head`] holding `row`, with the bottom panel under it; maximized, the panel alone.
fn with_bottom_panel(palette: Palette, row: Vec<AnyElement>, panel: Option<AnyElement>, maximized: bool) -> Div {
    let Some(panel) = panel else {
        return under_head(palette).children(row);
    };
    under_head(palette).child(
        v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .when(!maximized, |column| {
                column.child(h_flex().relative().flex_1().min_h(px(0.)).w_full().children(row))
            })
            .child(panel),
    )
}

/// A 28px icon button in the title bar.
fn bar_button(id: &'static str, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .active(|style| style.opacity(0.8))
        .child(glyph(icon, palette.icon).size(px(16.)))
        // A press here is the button's, as a menu trigger's is (`MenuTrigger`): it must not start the title bar's
        // window move, which would take the release and the click with it. Registered first, so it runs after the
        // caller's own `on_mouse_down` and `on_click` listeners in the bubble phase. GPUI's press-to-focus runs
        // after it, so a `track_focus` on the button does not take the focus on a press.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A press on `element` starts no window text selection, and still bubbles to what is under it. For space that moves
/// the window: on Wayland the compositor keeps the release of a window move, so a selection the press began would
/// never end, and the pointer moving over text afterwards would select it.
pub(crate) fn without_text_selection<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(MouseButton::Left, |_, _, cx| {
        gpui_kit::base::GlobalState::suppress_text_selection(cx)
    })
}

/// Set the kit's theme (gpui-component's global `Theme`, which its inputs, scrollbars and every Markdown view read) to
/// light or dark, with the interface font. It is one global, shared by every window, and other code can switch its mode
/// (`Theme::change`, which also loads the stock font back): so this asks the kit what it holds now rather than
/// remembering what it set last.
fn apply_kit_theme(dark: bool, window: &mut Window, cx: &mut App) {
    if !kit_theme_is(Theme::global(cx), dark) {
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        Theme::update(cx, |theme| {
            theme.font_family = FONT.into();
            theme.mono_font_family = crate::tokens::CODE_FONT.into();
            // No hairline under the title bar: the bar and the page share one background.
            theme.title_bar_border = gpui_kit::transparent_black();
        });
    }
    // The kit's own floating things (tooltips, context menus) wear the app's floating tier and hairline, so they follow
    // the Transparency setting with the app's menus (`frost::Tiers`).
    let solid = Palette::solid_for(dark);
    let palette = solid.frosted(crate::frost::shown());
    let theme = Theme::global(cx);
    // Both the line numbers and the code sit on the file pane's fill. The active line adds the same ink over both.
    let gutter = Some(transparent_black());
    let active_line = Some(palette.hover);
    let editor_style = &theme.highlight_theme.style;
    let editor_changed =
        editor_style.editor_gutter_background != gutter || editor_style.editor_active_line != active_line;
    if theme.popover != palette.menu
        || theme.border != palette.border
        || theme.popover_foreground != palette.foreground
        || editor_changed
    {
        Theme::update(cx, |theme| {
            theme.popover = palette.menu;
            theme.popover_foreground = palette.foreground;
            theme.border = palette.border;
            if editor_changed {
                let style = &mut Arc::make_mut(&mut theme.highlight_theme).style;
                style.editor_gutter_background = gutter;
                style.editor_active_line = active_line;
            }
        });
    }
    // The kit fills the clipped corners of scrolling Markdown tables with its Base background.
    // Use the transcript's pane color so the fill follows the rounded border on the window's ground.
    let pane = crate::frost::Look::now(&solid).veil.alpha(1.);
    if cx.global::<gpui_kit::base::Theme>().tokens.colors.background != pane {
        gpui_kit::base::Theme::global_mut(cx).tokens.colors.background = pane;
    }
}

/// Whether the kit's theme already is the one `apply_kit_theme` would set: the mode, and the font it sets after.
fn kit_theme_is(theme: &Theme, dark: bool) -> bool {
    theme.mode.is_dark() == dark
        && theme.font_family.as_ref() == FONT
        && theme.mono_font_family.as_ref() == crate::tokens::CODE_FONT
}

/// Up to two initials of a name, for the avatars: "Ada Lovelace" is "AL", "nexus-xyz" is "NE".
fn initials(name: &str) -> SharedString {
    let words: Vec<&str> = name.split_whitespace().collect();
    let letters: String = match words.as_slice() {
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
        [only] => only.chars().filter(|c| c.is_alphanumeric()).take(2).collect(),
        [] => "?".into(),
    };
    letters.to_uppercase().into()
}

#[cfg(test)]
mod tests {
    use super::navigation::history_step;
    use super::{FONT, Theme, ThemeMode, initials, kit_theme_is};

    /// A title bar (a button, then plain space that moves the window) over a line of conversation text, laid out at
    /// known places.
    struct BarProbe {
        pressed: std::rc::Rc<std::cell::Cell<usize>>,
        clicked: std::rc::Rc<std::cell::Cell<usize>>,
        /// Presses that reached the bar itself, where GPUI Kit's `TitleBar` starts its window move.
        bar: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl gpui_kit::Render for BarProbe {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px};
            let palette = crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Light,
                gpui_kit::WindowAppearance::Light,
            );
            let (pressed, clicked, bar) = (self.pressed.clone(), self.clicked.clone(), self.bar.clone());
            div()
                .size_full()
                .text_size(px(14.))
                .line_height(px(22.))
                .child(
                    div()
                        .flex()
                        .h(px(28.))
                        .on_mouse_down(gpui_kit::MouseButton::Left, move |_, _, _| bar.set(bar.get() + 1))
                        .child(
                            super::bar_button("probe-toggle", super::Lucide::PanelRightOpen, palette)
                                .on_mouse_down(gpui_kit::MouseButton::Left, move |_, _, _| {
                                    pressed.set(pressed.get() + 1)
                                })
                                .on_click(move |_, _, _| clicked.set(clicked.get() + 1)),
                        )
                        .child(
                            super::without_text_selection(div().id("probe-space"))
                                .w(px(100.))
                                .h_full(),
                        ),
                )
                .child(
                    div()
                        .mt(px(12.))
                        .w(px(240.))
                        .child(super::message_text::MessageText::new("probe-text", "conversation text")),
                )
        }
    }

    fn bar_probe(
        cx: &mut gpui_kit::TestAppContext,
    ) -> (
        &mut gpui_kit::VisualTestContext,
        [std::rc::Rc<std::cell::Cell<usize>>; 3],
    ) {
        use gpui_kit::AppContext;
        cx.update(gpui_kit::init);
        let counts = [(); 3].map(|_| std::rc::Rc::new(std::cell::Cell::new(0)));
        let probe = BarProbe {
            pressed: counts[0].clone(),
            clicked: counts[1].clone(),
            bar: counts[2].clone(),
        };
        let window = cx.add_window(move |window, cx| {
            let probe = cx.new(|_| probe);
            gpui_kit::base::Root::new(probe, window, cx)
        });
        let cx = gpui_kit::VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (cx, counts)
    }

    /// The release of a press that starts a window move never comes (the compositor keeps it on Wayland); the
    /// pointer then moves over the conversation's text with no button held. Returns the text that got selected.
    fn press_then_hover(cx: &mut gpui_kit::VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>) -> String {
        use gpui_kit::{Modifiers, MouseButton, point, px};
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(point(px(200.), px(50.)), None, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            gpui_kit::base::TextSelection::selected_text(window, cx).to_string()
        })
    }

    /// A title-bar button keeps its press and click, starts no window move, and leaves no text selection running.
    #[gpui_kit::test]
    fn bar_button_press_without_a_release_selects_nothing(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton, point, px};
        let (cx, [pressed, clicked, bar]) = bar_probe(cx);
        let button = point(px(14.), px(14.));
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::none());
        assert_eq!((pressed.get(), clicked.get()), (1, 1));
        assert_eq!(press_then_hover(cx, button), "");
        assert_eq!(
            (pressed.get(), bar.get()),
            (2, 0),
            "the bar never hears a button's press"
        );
    }

    /// A press on the bar's own space still reaches the bar, which moves the window, and leaves no text selection
    /// running.
    #[gpui_kit::test]
    fn window_drag_from_bar_space_selects_nothing(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{point, px};
        let (cx, [_, _, bar]) = bar_probe(cx);
        assert_eq!(press_then_hover(cx, point(px(70.), px(14.))), "");
        assert_eq!(bar.get(), 1);
    }

    /// Back and Forward (the keys, the mouse's buttons, the arrows) step one place, and stop at the ends.
    #[test]
    fn back_and_forward_step_one_place_and_stop_at_the_ends() {
        assert_eq!(history_step(0, 1, -1), None);
        assert_eq!(history_step(0, 1, 1), None);
        assert_eq!(history_step(2, 3, -1), Some(1));
        assert_eq!(history_step(1, 3, 1), Some(2));
        assert_eq!(history_step(2, 3, 1), None);
    }

    #[test]
    fn initials_take_the_first_and_last_words() {
        assert_eq!(initials("Ada Lovelace").as_ref(), "AL");
        assert_eq!(initials("nexus-xyz").as_ref(), "NE");
        assert_eq!(initials("").as_ref(), "?");
    }

    #[gpui_kit::test]
    fn editor_gutter_and_active_line_share_the_file_pane_surface(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        cx.add_empty_window().update(|window, cx| {
            for dark in [true, false] {
                super::apply_kit_theme(dark, window, cx);
                let palette = crate::palette::Palette::solid_for(dark).frosted(crate::frost::shown());
                let style = &Theme::global(cx).highlight_theme.style;
                assert_eq!(style.editor_gutter_background, Some(gpui_kit::transparent_black()));
                assert_eq!(style.editor_active_line, Some(palette.hover));
            }
        });
    }

    #[gpui_kit::test]
    fn markdown_table_corner_fill_uses_the_pane_color(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        cx.add_empty_window().update(|window, cx| {
            for dark in [true, false, true] {
                super::apply_kit_theme(dark, window, cx);
                let palette = crate::palette::Palette::solid_for(dark);
                let pane = crate::frost::Look::now(&palette).veil.alpha(1.);
                assert_eq!(gpui_kit::base::Theme::global(cx).tokens.colors.background, pane);
            }
        });
    }

    /// Started in Light on a dark system, the kit was switched back to dark after the first frame while the
    /// workspace remembered having applied Light, so Markdown kept the dark theme's white text on the light page.
    #[test]
    fn the_kit_theme_is_applied_again_when_its_mode_moved_underneath() {
        let mut theme = Theme::default();
        theme.font_family = FONT.into();
        theme.mono_font_family = crate::tokens::CODE_FONT.into();
        theme.mode = ThemeMode::Light;
        assert!(kit_theme_is(&theme, false));
        theme.mode = ThemeMode::Dark;
        assert!(!kit_theme_is(&theme, false));
        assert!(kit_theme_is(&theme, true));
        // `Theme::change` loads the stock font back: the interface font is set again.
        theme.font_family = "Inter".into();
        assert!(!kit_theme_is(&theme, true));
    }
}

/// Whether this app has an agent API to ask, from the saved settings and `NEXUS_AGENTS_API_URL`.
fn agent_configured() -> bool {
    nexus_desktop_core::agent::configured(
        crate::desktop_settings::load().agents_api_url.as_deref(),
        &crate::gateway::app_gateway_url(),
    )
}
