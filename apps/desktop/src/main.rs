//! Nexus Desktop on GPUI: the app drawn natively by GPUI over `nexus-client`. README.md says what it covers.

// A shipped Windows build opens no console window beside the app's own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// A writing open of the Code sessions' store waits for a running session's write lock (clippy.toml).
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
// Tests write the store as a running session does.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub(crate) use nexus_desktop_agents as agents;
// Voice mode (`crates/nexus-desktop-voice`), at its old `crate::voice` path.
pub(crate) use nexus_desktop_voice as voice;
// The Mac chat bar (`crates/nexus-desktop-chat-bar`), at its old `crate::chat_bar` path.
pub(crate) use nexus_desktop_chat_bar as chat_bar;
pub(crate) use nexus_desktop_sessions::cloud;
pub(crate) use nexus_desktop_sessions::code;
pub(crate) use nexus_desktop_sessions::code_media;
pub(crate) use nexus_desktop_sessions::code_run;
// The command tray (`crates/nexus-desktop-command-tray`), at its old `crate::command_tray` path.
pub(crate) use nexus_desktop_command_tray as command_tray;
// The saved editor and its launcher (`crates/nexus-desktop-sessions/src/editor_choice.rs`).
pub(crate) use gateway::backend;
pub(crate) use nexus_desktop_gateway as gateway;
pub(crate) use nexus_desktop_sessions::editor_choice;
// The keep-awake worker (`crates/nexus-desktop-keep-awake`), at its old `crate::keep_awake` path.
pub(crate) use nexus_desktop_keep_awake as keep_awake;
pub(crate) use nexus_desktop_sessions::machines;
mod onboarding;
// The native pages: Settings, Overview, Usage and the pull request page (`crates/nexus-desktop-pages`).
pub(crate) use nexus_desktop_pages as pages;
mod panel;
mod path_notices;
pub(crate) use nexus_desktop_sessions::pr_watch;
pub(crate) use nexus_desktop_sessions::pull_badge;
pub(crate) use nexus_desktop_sessions::pull_page;
// The global shortcuts and the login item (`crates/nexus-desktop-services/src/prefs.rs`).
pub(crate) use services::prefs;
mod record;
// Rich Markdown in a web view (`crates/nexus-desktop-rich-text`), at its old `crate::rich_text` path.
pub(crate) use nexus_desktop_rich_text as rich_text;
mod selection;
pub(crate) use nexus_desktop_sessions::outgoing;
pub(crate) use nexus_desktop_sessions::service;
pub(crate) use nexus_desktop_sessions::session_key;
pub(crate) use nexus_desktop_sessions::session_model;
// Setup lines (`crates/nexus-desktop-setup`), at their old `crate::setup` path.
pub(crate) use nexus_desktop_setup as setup;
// The side pane tools: Changes, Files, Terminal and Browser (`crates/nexus-desktop-side`).
pub(crate) use nexus_desktop_side as side;
mod tray;
#[cfg(test)]
mod vendor_names_tests;
// Web views in CEF and the web host process (`crates/nexus-desktop-web`), at their old `crate::web` paths.
pub(crate) use nexus_desktop_web as web;
mod windows;
mod workspace;

// State without a view (`crates/nexus-desktop-models`), at its old path.
pub(crate) use nexus_desktop_models as models;
// The config, the OS integrations and the Gateway wrappers (`crates/nexus-desktop-services`), at their old paths.
pub(crate) use nexus_desktop_services as services;
// Widgets, tokens and appearance (`crates/nexus-desktop-ui`), at their old `crate::ui` paths.
pub(crate) use nexus_desktop_ui as ui;
// Old module paths (`crate::wakeups`, `super::tokens`, ...) keep working through these re-exports.
#[rustfmt::skip]
pub(crate) use services::{app_id, artifact_refs, attachments, canon_keys, canon_preview, catalog, channel, connectivity, connector_gap, crash, desktop_settings, dictation, docs, feedback, http, keychain, launch, layout_dump, library, links, live_fields, local_providers_opt_in, local_store, logging, managed, mcp, measure, microphones, model, notify, owner, paths, revoked, settings, single_instance, stream, ui_thread, update_recovery, updates, wakeups, watchdog};
#[allow(unused_imports)]
pub(crate) use models::{agent, inbox, plan_book, project_create, project_import, project_store, projects_mode};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use services::guest;
#[cfg(unix)]
pub(crate) use services::stdio;
#[allow(unused_imports)]
pub(crate) use services::touch_id;
#[cfg(test)]
pub(crate) use services::vault_device;
pub(crate) use setup::{github_cli, limit_stop, pay_notice};
pub(crate) use workspace::{key_bindings, project_commands, project_groups};
#[rustfmt::skip]
pub(crate) use ui::{appearance, assets, chat_width, file_icons, frost, crew_route, external_link, i18n, machine_view, motion, palette, panel_motion, settings_fields, shortcut_label, snooze, title_bar, tokens, zoom};

use gpui_kit::*;

use crate::workspace::{
    AskAboutNexus, FindChat, MaximizeTerminal, NewConversation, NewTerminal, OpenAssistant, OpenSettings, ResetLayout,
    StashPrompt, SwitchAccount, ToggleChatBrowser, TogglePageCommentMode, ToggleSidebar,
};
#[cfg(test)]
use crate::workspace::{GoBack, GoForward, ToggleMaximizeWorkbench, ToggleSidePane, ToggleTerminal};

actions!(nexus, [Quit]);

/// Cmd+`key` on macOS, Ctrl+`key` elsewhere. GPUI's `secondary-` needs the OS at parse time, which
/// `KeyBinding::new` does not pass.
macro_rules! shortcut {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Back and forward in the history (`workspace/mod.rs`).
const GO_BACK: &str = if cfg!(target_os = "macos") { "cmd-[" } else { "alt-left" };
const GO_FORWARD: &str = if cfg!(target_os = "macos") {
    "cmd-]"
} else {
    "alt-right"
};

/// The app's keys. The Workbench's (`workspace/side_pane.rs`) take Ctrl on every platform, as Cursor and VS Code's
/// terminal keys: Cmd+` switches windows on macOS. The ones a person can change in Settings › Keyboard shortcuts come
/// from `key_bindings.rs`, with the keys they set.
fn key_bindings() -> Vec<KeyBinding> {
    key_bindings_with(canon_keys::enabled())
}

/// [`key_bindings`], with the canon's new keys (`services/canon_keys.rs`) in or out.
fn key_bindings_with(canon: bool) -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new(shortcut!("q"), Quit, None),
        // Another app window, from any window or field.
        KeyBinding::new(shortcut!("shift-n"), windows::NewWindow, None),
        KeyBinding::new(shortcut!("b"), ToggleSidebar, Some("Workspace")),
        KeyBinding::new(shortcut!("k"), FindChat, Some("Workspace")),
        // In the Workbench's Changes, its own find (`side/changes.rs`), as the Nexus app's `changes-find-view.ts`.
        KeyBinding::new(shortcut!("f"), side::changes::FindInChanges, Some("Changes")),
        // Park the draft, or bring a stashed one back (`workspace/stash.rs`), as the Nexus app's `stash-prompt`.
        KeyBinding::new(shortcut!("s"), StashPrompt, Some("Workspace")),
        // In an edited file in Files, save it instead (`side/file_view.rs`): the deeper context wins.
        KeyBinding::new(shortcut!("s"), side::file_view::SaveFile, Some("FileView")),
        KeyBinding::new("alt-shift-f", side::file_view::FormatDocument, Some("FileView")),
        KeyBinding::new("f12", gpui_kit::component::input::GoToDefinition, Some("FileView")),
        KeyBinding::new(
            "ctrl-space",
            gpui_kit::component::input::ShowCompletions,
            Some("FileView"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-b"
            } else {
                "ctrl-shift-b"
            },
            ToggleChatBrowser,
            Some("Workspace"),
        ),
        KeyBinding::new(shortcut!(","), OpenSettings, Some("Workspace")),
        // The Assistant, as its sidebar row's hint shows (`workspace/sidebar.rs`).
        KeyBinding::new(shortcut!("j"), OpenAssistant, Some("Workspace")),
        // A new conversation with Nexus, as the `+` over its thread shows (`workspace/assistant_conversations.rs`).
        KeyBinding::new(shortcut!("shift-j"), NewConversation, Some("Workspace")),
        // The account switcher, as its last row shows (`workspace/org_menu.rs`).
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "ctrl-cmd-o"
            } else {
                "ctrl-alt-o"
            },
            SwitchAccount,
            Some("Workspace"),
        ),
        // The open page's comment mode, as Claude's artifacts take Alt+C (`workspace/page_header.rs`). A text box keeps
        // the key: Option+C types ç on a Mac, and Ctrl+Alt is AltGr elsewhere.
        KeyBinding::new("alt-c", TogglePageCommentMode, Some("Workspace")),
        KeyBinding::new(
            "alt-c",
            gpui_kit::Unbind("workspace::TogglePageCommentMode".into()),
            Some("Workspace > Input"),
        ),
    ];
    if canon {
        bindings.extend([
            // ⌃⌘N is the canon's key (nav.yaml) for another window. Off a Mac, Ctrl+Alt is AltGr, so Ctrl+Shift+N is
            // the one key.
            #[cfg(target_os = "macos")]
            KeyBinding::new("ctrl-cmd-n", windows::NewWindow, None),
            // Ask about Nexus (the Assistant). Cmd+/ stays "Pick the model", the Nexus app's key (`key_bindings.rs`).
            // Shift+/ is ? where a platform reports the shifted key.
            KeyBinding::new(shortcut!("shift-/"), AskAboutNexus, Some("Workspace")),
            KeyBinding::new(shortcut!("shift-?"), AskAboutNexus, Some("Workspace")),
        ]);
    }
    bindings.extend(terminal_bindings(services::config::bottom_panel_enabled()));
    bindings.extend(key_bindings::bindings(&key_bindings::current()));
    bindings
}

/// ⇧⌃`: maximize the bottom panel when it is on, else a new terminal. Shift+` is ~ on most layouts, and some platforms
/// report the shifted key.
fn terminal_bindings(bottom_panel: bool) -> [KeyBinding; 2] {
    if bottom_panel {
        [
            KeyBinding::new(shortcut_label::MAXIMIZE_TERMINAL, MaximizeTerminal, Some("Workspace")),
            KeyBinding::new("ctrl-~", MaximizeTerminal, Some("Workspace")),
        ]
    } else {
        [
            KeyBinding::new(shortcut_label::NEW_TERMINAL, NewTerminal, Some("Workspace")),
            KeyBinding::new("ctrl-~", NewTerminal, Some("Workspace")),
        ]
    }
}

fn main() {
    // `npm run measure`'s first mark, the process start (`measure.rs`).
    measure::start();
    // Log lines on stderr at `NEXUS_LOG`'s level (`services/logging.rs`), in every process this binary runs.
    logging::install();
    // The interface keeps its choices (zoom, theme, language, ...) in this app's settings files (`ui/saved.rs`).
    services::ui_saved::install();
    // Code sessions reach the app's windows and plans through hooks, set before the service path below runs.
    code_run::app_hooks::install(
        windows::agent::run,
        pages::subscriptions::probe_all,
        pages::subscriptions::probe_usage_report,
    );
    // Code sessions drop the browser permission requests of ended runs through this hook (`side/browser/agent.rs`).
    side::browser::agent::install_prune();
    // Settings pages label account links with the Settings navigation's resolver (`workspace/settings_registry.rs`).
    pages::install_settings_resolver(workspace::settings_path_is_native);
    // Setup finds a package manager for the GitHub CLI on the agents' `PATH`.
    setup::github_cli::set_agent_path(|| code_run::agent_env().remove("PATH").unwrap_or_default());
    // `NEXUS_FROST_PREVIEW=1`: the windows stay opaque over a painted desktop (`ui/frost.rs`).
    frost::start_preview(services::config::frost_preview_is_on());
    // Chromium's helper processes, the web host process, the agent sandbox's Windows launcher, Code sessions' built-in
    // MCP server and the launcher of an Antigravity session's servers, the background service that keeps agents running
    // (`service.rs`) and the work on a screen recording (`--process-recording`, `--frames`, `record.rs`) are this binary
    // too: they stop here. With `NEXUS_DESKTOP_AGENT_SANDBOX` on, every other process installs the sandbox's hook.
    if let Some(code) = web::run_subprocess()
        .or_else(web::run_host)
        .or_else(services::agent_sandbox::serve)
        .or_else(mcp::serve)
        .or_else(nexus_desktop_mcp::browser::serve)
        .or_else(nexus_desktop_mcp::launch::serve)
        .or_else(service::serve)
        .or_else(record::cli)
        .or_else(services::resources::cli)
    {
        std::process::exit(code);
    }
    // Before anything prints: a print to a stderr whose reader is gone panics the app (`services/stdio.rs`).
    #[cfg(unix)]
    stdio::guard();
    // First in the app's own process: the version the core reports, and a panic anywhere after is kept for the next
    // start's crash prompt (`crash.rs`).
    crash::install();
    log::info!(
        "Nexus {} starting on {} (pid {})",
        env!("CARGO_PKG_VERSION"),
        crash::platform(),
        std::process::id()
    );
    // One copy per person: a second launch hands its arguments to the first, which comes forward, and exits.
    // A copy the running one started in its place (`workspace/sign_in.rs`) waits for it to quit instead.
    let run = paths::cache_dir().join("run");
    let launch = if services::config::restarted() {
        single_instance::claim_after_restart(&run)
    } else {
        single_instance::claim(&run)
    };
    let instance = match launch {
        single_instance::Launch::First(instance) => Some(instance),
        single_instance::Launch::HandedOff => {
            log::info!("another copy is running: it takes this launch, and this one exits");
            return;
        }
        single_instance::Launch::Unchecked(why) => {
            log::warn!("starting without the single-instance check: {why}");
            None
        }
    };
    // What the app, its agents and their tools use, every 5 s to `resources.jsonl` (`services/resources.rs`).
    services::resources::start();
    // What a later launch brings: its `nexus://` prompt links, or nothing (`services/links.rs`).
    let (arrive, arrivals) = futures::channel::mpsc::unbounded();
    if let Some(instance) = instance {
        instance.serve(move |handoff| {
            // A login item started while this copy runs is skipped.
            if handoff
                .args
                .iter()
                .any(|arg| arg == nexus_desktop_core::prefs::AUTOSTART_ARG)
            {
                return;
            }
            for arrival in links::arrivals(&handoff.args) {
                let _ = arrive.unbounded_send(arrival);
            }
        });
    }
    // Code sessions' notifications, shown on the UI thread (`notify.rs`).
    let notifications = notify::start();
    nexus_client::install_tls();
    // Checks wait for the workspace to say who is signed in (`updates::session`).
    updates::start();
    // Nexus's notice for desktop users, read apart from the updater (`services/server_notice.rs`).
    services::server_notice::start();
    // The Gateway's notices for this build, read through the app's Gateway client (`services/client_notices.rs`).
    services::client_notices::start(gateway::current_client);
    // The new session's background, built while the saved sign-in is read, so the first screen draws it at once. Not
    // for a launch that starts in the tray: its window may never open.
    if !(nexus_desktop_core::prefs::menu_bar_only(&desktop_settings::load()) || prefs::autostarted()) {
        workspace::prewarm_backdrop(palette::Palette::expected_at_launch());
    }
    log::debug!("start: the Gateway client");
    let (gateway, events) = gateway::Gateway::start();
    // Who is signed in, before the first window: it opens on the workspace or on sign-in, never on one then the other.
    gateway.preload(std::time::Duration::from_millis(1500));
    let gateway: std::sync::Arc<dyn backend::Backend> = std::sync::Arc::new(gateway);
    // The last light or dark, for windows that open before the desktop says which (`ui/appearance.rs`).
    appearance::start();
    // The interface's language, before any text is drawn (`ui/i18n.rs`).
    i18n::start();
    log::debug!("start: GPUI");
    let mut app = gpui_kit::application().with_assets(assets::Assets);
    if let Some(http) = http::Http::new() {
        app = app.with_http_client(http);
    }
    app.run(move |cx: &mut App| {
        ui_thread::mark();
        log::debug!("start: GPUI runs (+{} ms)", logging::since_start_ms());
        gpui_kit::init(cx);
        // Tooltips wait about a second, then hand off to the next control at once (`ui/tooltip.rs`).
        ui::tooltip::install(cx);
        // A sign-in's page opens through the system's opener, which says whether a browser came up (`external_link.rs`).
        cx.set_global(external_link::Opener::system());
        local_providers_opt_in::start(cx);
        pages::local_providers::start(cx);
        side::file_view::init_highlighting();
        // Grayscale text, as browsers draw it on Linux and macOS draws it today: GPUI's subpixel (ClearType-style) text
        // fringes every glyph with red and blue, which reads as cheap next to the web, and is wrong over a frosted
        // window anyway.
        cx.set_text_rendering_mode(gpui_kit::TextRenderingMode::Grayscale);
        // DM Sans (brand v5): the interface face on Linux, where GPUI resolves no system font (`tokens::UI_FONT`). macOS
        // and Windows draw the interface in the system font.
        let fonts = [
            include_bytes!("../assets/fonts/DMSans-Regular.ttf").as_slice(),
            include_bytes!("../assets/fonts/DMSans-Medium.ttf").as_slice(),
            include_bytes!("../assets/fonts/DMSans-SemiBold.ttf").as_slice(),
            include_bytes!("../assets/fonts/DMSans-Bold.ttf").as_slice(),
            // Its code face, which the Code views and hints ask for by name.
            include_bytes!("../assets/fonts/GeistMono-Regular.ttf").as_slice(),
            include_bytes!("../assets/fonts/GeistMono-Medium.ttf").as_slice(),
        ];
        if let Err(error) = cx
            .text_system()
            .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect())
        {
            log::warn!("fonts: {error}");
        }
        // The keys a person set in Settings › Keyboard shortcuts (`key_bindings.rs`), before the keymap is made.
        key_bindings::load();
        cx.bind_keys(key_bindings());
        cx.on_action(|_: &Quit, cx| cx.quit());
        // macOS keeps Check for Updates… in the application menu, New Window in File, Reset Layout in View and Send
        // Feedback… in Help; Windows and Linux have no app menu: updates stay in the tray and Settings, and Reset
        // Layout in the palette. Reset Layout is the bottom panel's, so it shows only when that panel is on.
        if cfg!(target_os = "macos") {
            let mut menus = vec![
                Menu::new("Nexus").items([
                    MenuItem::action("Check for Updates…", windows::CheckForUpdates),
                    MenuItem::separator(),
                    MenuItem::action("Quit Nexus", Quit),
                ]),
                Menu::new("File").items([MenuItem::action("New Window", windows::NewWindow)]),
            ];
            if services::config::bottom_panel_enabled() {
                menus.push(Menu::new("View").items([MenuItem::action("Reset Layout", ResetLayout)]));
            }
            menus.push(Menu::new("Help").items([MenuItem::action("Send Feedback…", windows::SendFeedback)]));
            cx.set_menus(menus);
        }
        // Text size and reduce motion (Settings › Appearance), before the first window draws.
        zoom::start(cx);
        // The system's reduce transparency (macOS, Windows), before the first window picks its background.
        frost::read_system();
        chat_width::start(cx);
        // "Show replies" (Settings › Appearance), read once.
        workspace::start_show_replies(cx);
        // "Mark a found setting" (Settings › Appearance), read once.
        workspace::start_found_mark(cx);
        // The UI-thread stall log, in debug builds or with NEXUS_UI_WATCHDOG=1 (`services/watchdog.rs`).
        watchdog::start(cx);
        // Started by the login item, or menu-bar only: just the tray item, the window when asked for. With no tray,
        // the window opens anyway, or nothing would show.
        let menu_bar_only = nexus_desktop_core::prefs::menu_bar_only(&desktop_settings::load());
        let window_at_launch = !(menu_bar_only || prefs::autostarted());
        // What each window drew, as JSON, with NEXUS_LAYOUT_DUMP=<file> (`services/layout_dump.rs`, `polish/`).
        layout_dump::start(cx);
        // A QA runner's socket, with NEXUS_DEBUG_DRIVER=<port>, in debug builds (`services/debug_driver.rs`).
        #[cfg(debug_assertions)]
        services::debug_driver::start(cx);
        // The tray item: with it, closing the window keeps the app running there. Without one (no
        // StatusNotifierItem host or libappindicator), closing the window quits. With a window at launch, it goes up
        // once that window has drawn (`launch.rs`).
        let commands = tray::start(cx, window_at_launch);
        // Screen recordings for agents (macOS): the recorder, before the shortcut that starts it.
        record::start(cx);
        // What the Mac chat bar takes from the windows, before the shortcut that opens it.
        chat_bar::install(windows::chat_bar_host(), cx);
        // The global shortcuts and the login item (`prefs.rs`).
        prefs::start(cx, shortcut_pressed);
        keep_awake::start(cx, || machines::get().holds());
        // Sign-out revokes this computer's notification device and withdraws its Remote control yes first, while the
        // token still works.
        gateway::set_before_sign_out(|url, client| Box::pin(windows::sign_out::before(url, client)));
        // The OS will-sleep notice: the device link says goodbye to its phones.
        services::will_sleep::start();
        // Whether the person is at this computer, so Gateway holds their phone pushes (`services/phone_presence.rs`).
        services::phone_presence::start(gateway::current_client, cx);
        #[cfg(target_os = "macos")]
        if menu_bar_only {
            // No Dock icon and no app menu, as `LSUIElement` gives an app.
            cx.set_activation_policy(ActivationPolicy::Accessory);
        }
        let open_now = commands.is_none() || window_at_launch;
        if !open_now {
            log::info!("no window at start (menu-bar only, or started at login): the tray opens one");
        }
        windows::start(gateway, events, arrivals, commands, open_now, cx);
        // Development and checks: open the panel once launched, as the tray's Ask Nexus does.
        if services::config::show_panel_at_launch() {
            cx.spawn(async |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                cx.update(panel::show);
            })
            .detach();
        }
        // Development and checks: open the feedback dialog once launched, as the tray's Send Feedback… does.
        if services::config::show_feedback_at_launch() {
            cx.spawn(async |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                cx.update(|cx| windows::run(tray::Command::Feedback, cx));
            })
            .detach();
        }
        show_notifications(notifications, cx);
    });
}

/// Shows each Code session notification, and opens its session when it is clicked.
fn show_notifications(mut notifications: futures::channel::mpsc::UnboundedReceiver<notify::Shown>, cx: &mut App) {
    // The name the notification service shows, and on Windows the AppUserModelID toasts need.
    cx.set_app_identity("xyz.nexus.desktop-gpui", "Nexus");
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        while let Some(shown) = notifications.next().await {
            cx.update(|cx| {
                cx.show_system_notification(SystemNotification {
                    tag: shown.tag.into(),
                    title: shown.title.into(),
                    body: shown.body.into(),
                    actions: shown
                        .actions
                        .into_iter()
                        .map(|(id, label)| SystemNotificationAction {
                            id: id.into(),
                            label: label.into(),
                        })
                        .collect(),
                })
            });
        }
    })
    .detach();
    cx.on_system_notification_response(move |response, cx| {
        // "Mute": the session's later moments stay quiet (Settings lists it); no window comes forward.
        if response.action_id.as_deref() == Some(notify::MUTE) {
            if let Err(error) = notify::mute(&response.tag) {
                eprintln!("nexus-desktop: notifications: mute: {error}");
            }
            return;
        }
        let opens = notify::clicked(&response.tag);
        // "Send to the agent": the pull request change goes to the session's agent, as the pull request card sends it.
        if response.action_id.as_deref() == Some(notify::SEND)
            && let Some(notify::Opens { thread_id, .. }) = opens.clone()
        {
            cx.spawn(async move |_| {
                if let Err(error) = crate::pr_watch::send(thread_id).await {
                    eprintln!("nexus-desktop: notifications: send to the agent: {error}");
                }
            })
            .detach();
            return;
        }
        // "Allow once": the approval is answered where the session runs, and no window comes forward. With no window
        // that runs it (the Nexus app holds the sessions), the session opens instead.
        if response.action_id.as_deref() == Some(notify::ALLOW)
            && let Some(notify::Opens {
                thread_id,
                allows: Some(request),
                ..
            }) = &opens
            && windows::allow_notified(cx, thread_id, request)
        {
            return;
        }
        let agent = notify::agent_clicked(&response.tag);
        // The organization's: its page, here when this build draws it, else in the browser (`path_notices.rs`).
        let nexus = notify::nexus_clicked(&response.tag).flatten();
        // The window focused last comes forward, or a new one when all were closed to the tray (`windows.rs`).
        windows::with_workspace(cx, move |workspace, window, cx| {
            if let Some(opens) = opens {
                workspace.open_notified(&opens.thread_id, opens.pull, window, cx);
            }
            // The Assistant's: its pane, on the conversation (`agent.rs`).
            if let Some(conversation) = agent {
                workspace.open_agent(conversation, window, cx);
            }
            if let Some(path) = nexus {
                workspace.open_nexus_path(&path, window, cx);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    /// The services crate reads the app's version from this crate's Cargo.toml (its `build.rs`), which the release bumps.
    #[test]
    fn the_services_crate_reports_the_apps_version() {
        if option_env!("NEXUS_DESKTOP_BUILD_VERSION").is_none() {
            assert_eq!(crate::channel::VERSION, env!("CARGO_PKG_VERSION"));
        }
    }

    /// The Workbench's keys, and New Window, reach the workspace with the composer's text field focused, which has keys
    /// of its own (its context is `Input`, under `Workspace`).
    #[test]
    fn workbench_keys_reach_the_workspace_from_the_composer() {
        let keymap = Keymap::new(key_bindings_with(false));
        let stack = [
            KeyContext::parse("Workspace").unwrap(),
            KeyContext::parse("Input").unwrap(),
        ];
        let action = |keys: &'static str| {
            let (bindings, pending) = keymap.bindings_for_input(&[Keystroke::parse(keys).unwrap()], &stack);
            assert!(!pending, "{keys} waits for more keys");
            bindings.first().map(|binding| binding.action().boxed_clone())
        };
        let is = |keys, expected: &dyn Action| {
            let found = action(keys).unwrap_or_else(|| panic!("{keys} is not bound"));
            assert!(found.partial_eq(expected), "{keys} runs {}", found.name());
        };
        is("ctrl-`", &ToggleTerminal);
        // The bottom panel is off by default: ⇧⌃` is New terminal.
        is(shortcut_label::NEW_TERMINAL, &NewTerminal);
        is("ctrl-~", &NewTerminal);
        is(shortcut_label::MAXIMIZE_WORKBENCH, &ToggleMaximizeWorkbench);
        is(
            if cfg!(target_os = "macos") {
                "cmd-shift-n"
            } else {
                "ctrl-shift-n"
            },
            &windows::NewWindow,
        );
        // The canon's keys are off until the cutover: the default bindings leave them out.
        assert!(action("ctrl-cmd-n").is_none());
        assert!(
            action(if cfg!(target_os = "macos") {
                "cmd-shift-/"
            } else {
                "ctrl-shift-/"
            })
            .is_none()
        );
        // Off a Mac, Ctrl+Alt is AltGr, so Ctrl+Alt+\\ leaves a text box alone, as the Nexus app's `forPlatform`.
        if cfg!(target_os = "macos") {
            is(shortcut_label::TOGGLE_SIDE_PANE, &ToggleSidePane);
        } else {
            assert!(action(shortcut_label::TOGGLE_SIDE_PANE).is_none());
        }
        // The keys the Back and Forward hints show.
        is(GO_BACK, &GoBack);
        is(GO_FORWARD, &GoForward);
    }

    /// With the bottom panel on, ⇧⌃` maximizes it instead of opening a new terminal.
    #[test]
    fn shift_ctrl_backtick_maximizes_the_bottom_panel_when_it_is_on() {
        for (bottom_panel, expected) in [
            (false, &NewTerminal as &dyn Action),
            (true, &MaximizeTerminal as &dyn Action),
        ] {
            let keymap = Keymap::new(terminal_bindings(bottom_panel).into());
            let stack = [KeyContext::parse("Workspace").unwrap()];
            for keys in [shortcut_label::MAXIMIZE_TERMINAL, "ctrl-~"] {
                let (bindings, _) = keymap.bindings_for_input(&[Keystroke::parse(keys).unwrap()], &stack);
                let found = bindings.first().expect("bound").action().boxed_clone();
                assert!(found.partial_eq(expected), "{keys} runs {}", found.name());
            }
        }
    }

    /// With the canon's keys on: Ask about Nexus, and a second key for a new window on a Mac. Cmd+/ stays the Nexus
    /// app's "Pick the model".
    #[test]
    fn canon_keys_are_bound_when_on() {
        let keymap = Keymap::new(key_bindings_with(true));
        let stack = [KeyContext::parse("Workspace").unwrap()];
        let is = |keys: &'static str, expected: &dyn Action| {
            let (bindings, _) = keymap.bindings_for_input(&[Keystroke::parse(keys).unwrap()], &stack);
            let found = bindings.first().unwrap_or_else(|| panic!("{keys} is not bound"));
            assert!(
                found.action().partial_eq(expected),
                "{keys} runs {}",
                found.action().name()
            );
        };
        if cfg!(target_os = "macos") {
            is("ctrl-cmd-n", &windows::NewWindow);
        }
        is(
            if cfg!(target_os = "macos") {
                "cmd-shift-/"
            } else {
                "ctrl-shift-/"
            },
            &AskAboutNexus,
        );
    }

    /// The hinted Back and Forward keys run from anywhere in the window, not only from the composer.
    #[test]
    fn back_and_forward_keys_reach_the_workspace() {
        let keymap = Keymap::new(key_bindings());
        let stack = [KeyContext::parse("Workspace").unwrap()];
        for (keys, expected) in [(GO_BACK, &GoBack as &dyn Action), (GO_FORWARD, &GoForward)] {
            let (bindings, _) = keymap.bindings_for_input(&[Keystroke::parse(keys).unwrap()], &stack);
            let found = bindings.first().unwrap_or_else(|| panic!("{keys} is not bound"));
            assert!(
                found.action().partial_eq(expected),
                "{keys} runs {}",
                found.action().name()
            );
        }
    }

    /// A real notification through GPUI's platform layer, for a person to see: run with
    /// `cargo test real_notification -- --ignored`. It goes through [`notify::GpuiNotifier`] and the UI thread's queue,
    /// as a Code session's does.
    #[test]
    #[ignore = "shows a notification on this computer's desktop"]
    fn real_notification() {
        let mut shown = notify::start();
        notify::Notifier::show(&notify::GpuiNotifier, None, "t-check", "Nexus check", "Finished");
        let shown = shown.try_recv().expect("queued");
        gpui_kit::application().run(move |cx: &mut App| {
            cx.set_app_identity("xyz.nexus.desktop-gpui", "Nexus");
            cx.show_system_notification(SystemNotification {
                tag: shown.tag.into(),
                title: shown.title.into(),
                body: shown.body.into(),
                actions: Vec::new(),
            });
            cx.spawn(async |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    /// The launcher entry names the window's app_id, so the taskbar and KWin's title bar find its icon.
    #[test]
    fn the_launcher_entry_names_the_app_id() {
        let entry = include_str!("../packaging/linux/nexus-desktop-gpui.desktop");
        assert!(
            entry
                .lines()
                .any(|line| line == format!("StartupWMClass={}", app_id::DEFAULT))
        );
        assert_eq!(env!("CARGO_BIN_NAME"), app_id::DEFAULT);
    }
}

/// A global shortcut's press (`prefs::start`). The Mac chat bar takes the panel's shortcut while it is on (`chat_bar`).
fn shortcut_pressed(cx: &mut gpui_kit::App, slot: nexus_desktop_core::prefs::Slot) {
    match slot {
        nexus_desktop_core::prefs::Slot::Panel if chat_bar::enabled() => chat_bar::toggle(cx),
        nexus_desktop_core::prefs::Slot::Panel => panel::toggle(cx),
        nexus_desktop_core::prefs::Slot::Record => record::toggle(cx),
    }
}
