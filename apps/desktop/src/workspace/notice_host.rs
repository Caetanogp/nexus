//! The workbench's notice at the foot of the window, as the Nexus app's (`notice-host.tsx`, `.wb-toast`): one line,
//! its action (Undo after an archive) when it has one, and Dismiss. One at a time, and a newer one replaces the older
//! (`nexus_desktop_core::notice`). It stays over the foot of whichever page is open, so it outlives the menu or the
//! session that raised it.
//!
//! Under those, the notice Nexus posts for desktop users (`services/server_notice.rs`): it shows while the window has
//! no notice of its own, with Download and Dismiss. Dismiss hides it until it changes or the app restarts.
//!
//! Between the two, the notices Nexus staff send through the Gateway (`services/client_notices.rs`): the most severe
//! one that is not dismissed, with its title, its message, Open when its link is allowed, and Dismiss, which is for good.
//!
//! Under the Gateway's notices, the notice that Nexus servers hold the organization's Remote control sessions
//! (`notice_host/held.rs`).

mod held;

use crate::workspace::glass::FloatingGround;
use std::time::Duration;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::notice::{Notice, Notices};

use super::Workspace;
use crate::pages::ui;
use crate::palette::Palette;

/// The widest a notice gets, where the composer gives it the room.
const NOTICE_WIDTH: f32 = 560.;

/// What a notice's action does, run by this window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeDo {
    /// Undo: bring these sessions back from the archive (`restoreSessions`).
    Restore(Vec<String>),
    /// Undo: put back what session `thread_id`'s agent changed through an app action (`archive.rs`).
    UndoAppAction {
        thread_id: String,
        token: String,
    },
    /// Restore only the command receipts deleted by this notice's batch.
    RestoreCommands(Entity<crate::side::shared_terminals::SharedTerminals>, Vec<String>),
    /// Undo: put back what the dropped sessions changed (`session_drop_undo.rs`).
    UndoDrop(Vec<super::session_drop_undo::DropUndo>),
    /// Undo: put a deleted section back, with its sessions, folded again if it was (`sidebar_sections.rs`).
    RestoreSection(crate::project_groups::RemovedSection, bool),
    ForceDelete {
        session: String,
        title: String,
    },
    ConfirmDelete {
        session: String,
        dismiss: FocusHandle,
    },
}

impl NoticeDo {
    fn is_delete(&self) -> bool {
        matches!(self, Self::ForceDelete { .. } | Self::ConfirmDelete { .. })
    }
}

/// The notice's state in one app window.
pub type NoticeState = Notices<NoticeDo>;

/// What the notice asks of its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeEvent {
    /// The person pressed the action of the notice with this id. The window runs it (`run_notice_action`).
    Act(u64),
}

/// The notice at the foot of one window, with its exit. It is its own view: a notice that comes, goes or fades
/// notifies it, not the Workspace, so the panes that observe the Workspace (`pane.rs`) keep their cached frames.
#[derive(Default)]
pub(super) struct NoticeHost {
    list: NoticeState,
    motion: crate::command_tray::Motion,
    /// The notice on screen, kept through its exit after it is dismissed.
    closing: Option<Notice<NoticeDo>>,
    /// Nexus's notice for this build, if it has one (`services/server_notice.rs`).
    server: Option<nexus_desktop_updates::notice::Shown>,
    /// The server notice that Dismiss hid. A changed notice shows again.
    server_dismissed: Option<nexus_desktop_updates::notice::Shown>,
    _server_watch: Option<Task<()>>,
    /// The Gateway's notices, dismissed ones marked (`services/client_notices.rs`).
    client: Vec<crate::services::client_notices::ClientNotice>,
    _client_watch: Option<Task<()>>,
    /// Whether Nexus servers hold the organization's sessions (`services/held_sessions.rs`).
    held: crate::services::held_sessions::Feed,
    /// The organization this window shows, and whether the person is its owner or an admin.
    held_scope: Option<(String, bool)>,
    _held_watch: Option<Task<()>>,
}

impl EventEmitter<NoticeEvent> for NoticeHost {}

impl NoticeHost {
    /// A window's notice view, whose action presses reach `run_notice_action`.
    pub(super) fn mount(
        subscriptions: &mut Vec<Subscription>,
        panel: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let notices = cx.new(|cx| {
            let mut host = Self::default();
            // The panel's window is the chat alone: Settings there has the update.
            if !panel {
                host.follow_server_notice(cx);
                host.follow_client_notices(cx);
                host.follow_held_sessions(cx);
            }
            host
        });
        subscriptions.push(cx.subscribe_in(
            &notices,
            window,
            |this, _, event: &NoticeEvent, window, cx| match event {
                NoticeEvent::Act(id) => this.run_notice_action(*id, window, cx),
            },
        ));
        notices
    }

    /// Show Nexus's notice for this build as it changes.
    fn follow_server_notice(&mut self, cx: &mut Context<Self>) {
        let mut changes = crate::services::server_notice::subscribe();
        let now = changes.borrow_and_update().clone();
        self.set_server(now.as_ref().and_then(crate::services::server_notice::shown), cx);
        self._server_watch = Some(cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let notice = changes.borrow_and_update().clone();
                let shown = notice.as_ref().and_then(crate::services::server_notice::shown);
                if this.update(cx, |this, cx| this.set_server(shown, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// Show the Gateway's notices as they change.
    fn follow_client_notices(&mut self, cx: &mut Context<Self>) {
        let mut changes = crate::services::client_notices::subscribe();
        let now = changes.borrow_and_update().clone();
        self.set_client(now, cx);
        self._client_watch = Some(cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let notices = changes.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.set_client(notices, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    pub(super) fn set_client(
        &mut self,
        notices: Vec<crate::services::client_notices::ClientNotice>,
        cx: &mut Context<Self>,
    ) {
        if self.client != notices {
            self.client = notices;
            cx.notify();
        }
    }

    /// The Gateway notice to draw: while no notice of this window's is on screen or leaving.
    fn client_on_screen(&self) -> Option<&crate::services::client_notices::ClientNotice> {
        let busy = self.list.current().is_some() || self.motion.visible();
        crate::services::client_notices::choose(&self.client, busy)
    }

    /// Dismiss the Gateway notice for good. It leaves every window at once, when the reader answers.
    fn dismiss_client(&mut self, id: &str, cx: &mut Context<Self>) {
        for notice in self.client.iter_mut().filter(|notice| notice.id == id) {
            notice.dismissed = true;
        }
        crate::services::client_notices::dismiss(id);
        cx.notify();
    }

    /// The Gateway notice, at the foot of the window: its title and message, Open and Dismiss.
    fn client_card(&self, width: f32, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::services::client_notices::Severity;
        let shown = self.client_on_screen()?.clone();
        let id = shown.id.clone();
        let loud = shown.severity != Severity::Info;
        let card = h_flex()
            .id("wb-client-notice")
            .occlude()
            .max_w(px(width))
            .gap(px(12.))
            .py(px(8.))
            .px(px(12.))
            .rounded(px(12.))
            .floating_ground(12.0, palette.pop, true, &palette)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(13.))
            .text_color(if loud { palette.foreground } else { palette.muted })
            .child(
                h_flex()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .child(div().flex_none().size(px(5.)).rounded_full().bg(if loud {
                        palette.warning
                    } else {
                        palette.faint
                    }))
                    .child(
                        div()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(SharedString::from(shown.title.clone())),
                            )
                            .child(SharedString::from(shown.message.clone())),
                    ),
            )
            .children(shown.url.clone().map(|url| {
                ui::button("wb-client-notice-open", "Open", palette)
                    .on_click(move |_, _, cx| crate::external_link::open(&url, cx))
            }))
            .child(
                ui::button("wb-client-notice-dismiss", "Dismiss", palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.dismiss_client(&id, cx))),
            );
        Some(
            deferred(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(16.))
                    .px(px(16.))
                    .justify_center()
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Nexus's notice for this build, or none.
    pub(super) fn set_server(&mut self, shown: Option<nexus_desktop_updates::notice::Shown>, cx: &mut Context<Self>) {
        if self.server != shown {
            self.server = shown;
            cx.notify();
        }
    }

    /// Hide the server notice on screen until it changes.
    fn dismiss_server(&mut self, cx: &mut Context<Self>) {
        self.server_dismissed = self.server.clone();
        cx.notify();
    }

    /// The server notice to draw: while no notice of this window's is on screen or leaving, and until Dismiss.
    fn server_on_screen(&self) -> Option<&nexus_desktop_updates::notice::Shown> {
        let shown = self.server.as_ref()?;
        let free = self.list.current().is_none() && !self.motion.visible();
        (free && self.server_dismissed.as_ref() != Some(shown)).then_some(shown)
    }

    /// The server notice, at the foot of the window: its text, Download and Dismiss.
    fn server_card(&self, width: f32, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.server_on_screen()?.clone();
        let url = shown.url.clone();
        let download = if shown.required {
            ui::primary_button("wb-server-notice-download", "Download", palette)
        } else {
            ui::button("wb-server-notice-download", "Download", palette)
        };
        let card = h_flex()
            .id("wb-server-notice")
            .occlude()
            .max_w(px(width))
            .gap(px(12.))
            .py(px(8.))
            .px(px(12.))
            .rounded(px(12.))
            .floating_ground(12.0, palette.pop, true, &palette)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(13.))
            .text_color(if shown.required {
                palette.foreground
            } else {
                palette.muted
            })
            .child(
                h_flex()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .child(div().flex_none().size(px(5.)).rounded_full().bg(if shown.required {
                        palette.warning
                    } else {
                        palette.faint
                    }))
                    .child(div().min_w(px(0.)).child(SharedString::from(shown.text.clone()))),
            )
            .child(download.on_click(move |_, _, cx| crate::external_link::open(&url, cx)))
            .child(
                ui::button("wb-server-notice-dismiss", "Dismiss", palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.dismiss_server(cx))),
            );
        Some(
            deferred(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(16.))
                    .px(px(16.))
                    .justify_center()
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The notice on screen, if any.
    #[cfg(test)]
    pub(super) fn current(&self) -> Option<&Notice<NoticeDo>> {
        self.list.current()
    }

    /// Show `text`, with `action`'s button when given, in place of any notice on screen, until it is dismissed.
    pub(super) fn show(
        &mut self,
        text: impl Into<String>,
        action: Option<(String, NoticeDo)>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.list.show(text, action);
        cx.notify();
        id
    }

    /// Show `text` for `stay`, as [`Self::show`].
    pub(super) fn show_for(
        &mut self,
        text: impl Into<String>,
        action: Option<(String, NoticeDo)>,
        stay: Duration,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.show(text, action, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stay).await;
            // A newer notice is not this one's to take away. A closed window has no notice left to take away.
            this.update(cx, |this, cx| this.dismiss(Some(id), cx)).ok();
        })
        .detach();
        id
    }

    /// Take the notice with `id` away, or whichever is on screen for `None`. Answers whether one went.
    pub(super) fn dismiss(&mut self, id: Option<u64>, cx: &mut Context<Self>) -> bool {
        let gone = self.list.dismiss(id);
        if gone {
            cx.notify();
        }
        gone
    }

    /// Take away a delete warning or its confirmation, and no other notice.
    pub(super) fn dismiss_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(notice) = self.list.current()
            && notice.action.as_ref().is_some_and(|(_, action)| action.is_delete())
        {
            let id = notice.id;
            self.dismiss(Some(id), cx);
        }
    }

    /// The action of the notice with `id`, once, while it is still the one on screen. The notice goes with it.
    pub(super) fn take_action(&mut self, id: u64, cx: &mut Context<Self>) -> Option<NoticeDo> {
        let action = self.list.run_action(id);
        cx.notify();
        action
    }

    /// The notice over the foot of the window, centred, with its action and Dismiss.
    fn card(&mut self, width: f32, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.list.current().is_some();
        let opacity = self.motion.sample(active, cx);
        if let Some(notice) = self.list.current() {
            self.closing = Some(notice.clone());
        }
        if !active && !self.motion.visible() {
            self.closing = None;
            return None;
        }
        let notice = self.closing.as_ref()?;
        let id = notice.id;
        let card = h_flex()
            .id("wb-notice")
            .debug_selector(|| "notice-card".into())
            .opacity(opacity)
            .relative()
            .top(px(6. * (1. - opacity)))
            .occlude()
            .max_w(px(width))
            .gap(px(12.))
            .py(px(8.))
            .px(px(12.))
            .rounded(px(12.))
            .floating_ground(12.0, palette.pop, true, &palette)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(
                h_flex()
                    .min_w(px(0.))
                    .gap(px(8.))
                    // The notice's dot (`.wb-notice::before`).
                    .child(div().flex_none().size(px(5.)).rounded_full().bg(palette.faint))
                    .child(div().min_w(px(0.)).child(SharedString::from(notice.text.clone()))),
            )
            .children(notice.action.as_ref().map(|(label, action)| {
                let label = SharedString::from(label.clone());
                let destructive = action.is_delete();
                let button = if destructive {
                    ui::danger_button("wb-notice-action", label, palette)
                } else {
                    ui::button("wb-notice-action", label, palette)
                };
                button.when(active, |button| {
                    button.on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                        if !destructive || event.click_count() == 1 {
                            cx.emit(NoticeEvent::Act(id));
                        }
                    }))
                })
            }))
            .child(
                ui::button("wb-notice-dismiss", "Dismiss", palette)
                    .when_some(
                        notice.action.as_ref().and_then(|(_, action)| match action {
                            NoticeDo::ConfirmDelete { dismiss, .. } => Some(dismiss),
                            _ => None,
                        }),
                        |button, dismiss| {
                            button
                                .track_focus(dismiss)
                                .border_1()
                                .border_color(transparent_black())
                                .focus(|style| style.border_color(palette.muted))
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dismiss(Some(id), cx);
                    })),
            );
        Some(
            deferred(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(16.))
                    .px(px(16.))
                    .justify_center()
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl Render for NoticeHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A narrowed composer narrows the notice over it.
        let width = crate::chat_width::of(window.window_handle().window_id())
            .composer
            .min(NOTICE_WIDTH);
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        self.card(width, palette, cx)
            .or_else(|| self.client_card(width, palette, cx))
            .or_else(|| self.held_card(width, palette, cx))
            .or_else(|| self.server_card(width, palette, cx))
            .unwrap_or_else(|| div().into_any_element())
    }
}

/// Everything else a window keeps about the prompts that appear over its content: the update, withdrawn-build and
/// offline notices, the crash and usage questions, and the feedback dialog. Each still draws as part of the window.
pub(super) struct Prompts {
    /// A verified update's toast, in an app window (`update_toast.rs`).
    pub(super) update_toast: super::update_toast::UpdateToast,
    /// The notice for a withdrawn build, in an app window (`revoked_notice.rs`).
    pub(super) revoked_notice: super::revoked_notice::RevokedNotice,
    /// The card for a device that signed in to the person's account, its own view (`device_notice.rs`).
    pub(super) device_notice: Entity<super::device_notice::DeviceNotice>,
    /// The one offline strip under the title bar (`offline_strip.rs`).
    pub(super) offline_strip: super::offline_strip::OfflineStrip,
    /// The review of agents an update stopped (`update_restart.rs`).
    pub(super) update_restart: super::update_restart::UpdateRestart,
    /// "Restart with N agents running?" before an update, its own view (`restart_prompt.rs`).
    pub(super) restart_prompt: Entity<super::restart_prompt::RestartPrompt>,
    /// The prompt after a crash, its own view (`crash_prompt.rs`), and the send or the read of the crash in flight.
    pub(super) crash_prompt: Entity<super::crash_prompt::CrashPrompt>,
    pub(super) crash_task: Option<Task<()>>,
    /// The first start's question about usage data, its own view (`usage_prompt.rs`).
    pub(super) usage_prompt: Entity<super::usage_prompt::UsagePrompt>,
    /// "Enable Remote control on this computer?", asked by the app itself (`remote_control_prompt.rs`).
    pub(super) remote_control_prompt: Entity<super::remote_control_prompt::RemoteControlPrompt>,
    /// The prompt for a client that asks for outside access, its own view (`outside_prompt.rs`).
    pub(super) outside_prompt: Entity<super::outside_prompt::OutsidePrompt>,
    /// Send Feedback… (`feedback_dialog.rs`).
    pub(super) feedback: super::feedback_dialog::FeedbackSlot,
}

impl Prompts {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        update_toast: super::update_toast::UpdateToast,
        revoked_notice: super::revoked_notice::RevokedNotice,
        device_notice: Entity<super::device_notice::DeviceNotice>,
        offline_strip: super::offline_strip::OfflineStrip,
        crash_prompt: Entity<super::crash_prompt::CrashPrompt>,
        usage_prompt: Entity<super::usage_prompt::UsagePrompt>,
        outside_prompt: Entity<super::outside_prompt::OutsidePrompt>,
        restart_prompt: Entity<super::restart_prompt::RestartPrompt>,
        remote_control_prompt: Entity<super::remote_control_prompt::RemoteControlPrompt>,
    ) -> Self {
        Self {
            update_toast,
            revoked_notice,
            device_notice,
            offline_strip,
            update_restart: Default::default(),
            restart_prompt,
            crash_prompt,
            crash_task: None,
            usage_prompt,
            outside_prompt,
            remote_control_prompt,
            feedback: Default::default(),
        }
    }
}

impl Workspace {
    /// Show `text` at the foot of the window for `stay`, with `action`'s button when given, in place of any notice on
    /// screen. Answers the notice's id, for its owner to take it away early.
    pub(super) fn show_notice(
        &mut self,
        text: impl Into<String>,
        action: Option<(&str, NoticeDo)>,
        stay: Duration,
        cx: &mut Context<Self>,
    ) -> u64 {
        let action = action.map(|(label, action)| (label.to_string(), action));
        self.notices
            .update(cx, |notices, cx| notices.show_for(text, action, stay, cx))
    }

    pub(super) fn show_delete_warning(&mut self, session: String, title: String, cx: &mut Context<Self>) {
        let text = format!("“{title}” has uncommitted changes or unpushed commits.");
        let action = Some(("Force delete".to_string(), NoticeDo::ForceDelete { session, title }));
        self.notices.update(cx, |notices, cx| {
            notices.show(text, action, cx);
        });
    }

    pub(super) fn dismiss_delete_notice(&mut self, cx: &mut Context<Self>) {
        self.notices.update(cx, |notices, cx| notices.dismiss_delete(cx));
    }

    pub(super) fn run_notice_action(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        match self.notices.update(cx, |notices, cx| notices.take_action(id, cx)) {
            Some(NoticeDo::Restore(ids)) => self.restore_sessions(ids, cx),
            Some(NoticeDo::UndoAppAction { thread_id, token }) => self.undo_app_action(&thread_id, token, cx),
            Some(NoticeDo::RestoreCommands(source, ids)) => {
                source.update(cx, |source, cx| source.undo_delete(ids, cx));
            }
            Some(NoticeDo::UndoDrop(undo)) => self.undo_drop(undo, cx),
            Some(NoticeDo::RestoreSection(removed, folded)) => self.restore_section(removed, folded, cx),
            Some(NoticeDo::ForceDelete { session, title }) => {
                let dismiss = cx.focus_handle();
                window.focus(&dismiss, cx);
                self.notices.update(cx, |notices, cx| {
                    notices.show(
                        format!("This deletes “{title}” and its worktree, including uncommitted changes and any nested repositories or submodules. Local-only commits in nested repositories or on a detached HEAD can be lost."),
                        Some(("Confirm delete".into(), NoticeDo::ConfirmDelete { session, dismiss })),
                        cx,
                    );
                });
            }
            Some(NoticeDo::ConfirmDelete { session, .. }) => self.delete_session_on_runner(session, true, window, cx),
            None => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let _agents = crate::code_run::fixture_agents(Vec::new());
        let (gateway, _events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                std::sync::Arc::new(gateway),
                events,
                arrivals,
                false,
                crate::workspace::machine_source::MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = Task::ready(());
            workspace
        })
    }

    #[gpui_kit::test]
    fn dirty_worktree_delete_uses_the_warning_for_both_presses(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx);
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        workspace.update_in(cx, |workspace, window, cx| {
            let sent = requests.clone();
            let runs = super::super::runs::Runs::deferred(
                "test-machine",
                std::sync::Arc::new(move |command, args| {
                    sent.lock().unwrap().push((command, args));
                    let (send, receive) = futures::channel::oneshot::channel();
                    let _ = send.send(Ok(serde_json::Value::Null));
                    receive
                }),
            );
            workspace.code_state.run_fixtures.insert("dirty".into(), runs);
            workspace.show_delete_warning("dirty".into(), "Dirty worktree".into(), cx);
            let warning = workspace.notices.read(cx).current().unwrap().clone();
            let first = warning.id;
            assert_eq!(warning.action.as_ref().unwrap().0, "Force delete");
            workspace.run_notice_action(first, window, cx);
            let confirmation = workspace.notices.read(cx).current().unwrap().clone();
            let second = confirmation.id;
            assert_eq!(confirmation.action.as_ref().unwrap().0, "Confirm delete");
            assert!(confirmation.text.contains("submodules"));
            assert!(confirmation.text.contains("detached HEAD"));
            workspace.run_notice_action(first, window, cx);
            assert!(requests.lock().unwrap().is_empty());
            workspace.run_notice_action(second, window, cx);
            assert_eq!(
                *requests.lock().unwrap(),
                vec![(
                    "wb_thread_delete",
                    serde_json::json!({
                        "threadId": "dirty",
                        "discardUncommitted": true,
                        "offerDiscardUncommitted": false,
                    })
                )]
            );
        });
    }

    #[gpui_kit::test]
    fn an_agent_s_change_names_its_session_and_undo_sends_the_token_back(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx);
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        workspace.update_in(cx, |workspace, window, cx| {
            let sent = requests.clone();
            let runs = super::super::runs::Runs::deferred(
                "test-machine",
                std::sync::Arc::new(move |command, args| {
                    sent.lock().unwrap().push((command, args));
                    let (send, receive) = futures::channel::oneshot::channel();
                    let _ = send.send(Ok(serde_json::Value::Null));
                    receive
                }),
            );
            workspace.code_state.run_fixtures.insert("lead".into(), runs);
            workspace.on_code_events(
                vec![crate::code_run::CodeEvent::AppAction(
                    nexus_workbench::app_actions::Notice {
                        thread_id: "lead".into(),
                        action: "session.archive".into(),
                        text: "“Clean up” archived 2 sessions.".into(),
                        undo: Some("u_1".into()),
                    },
                )],
                window,
                cx,
            );
            let notice = workspace.notices.read(cx).current().unwrap().clone();
            assert_eq!(notice.text, "“Clean up” archived 2 sessions.");
            assert_eq!(notice.action.as_ref().unwrap().0, "Undo");
            workspace.run_notice_action(notice.id, window, cx);
            assert_eq!(
                *requests.lock().unwrap(),
                vec![("wb_app_action_undo", serde_json::json!({ "token": "u_1" }))]
            );
        });
    }

    #[gpui_kit::test]
    fn dismissal_retains_the_notice_for_exit_and_replacement_keeps_the_new_action(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx);
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        notices.update(cx, |notices, cx| {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            let first = notices.show(
                "Deleted commands",
                Some(("Undo".into(), NoticeDo::Restore(vec!["first".into()]))),
                cx,
            );
            assert!(notices.card(NOTICE_WIDTH, palette, cx).is_some());
            assert!(notices.dismiss(Some(first), cx));
            let closing = notices.card(NOTICE_WIDTH, palette, cx);
            if cx.reduce_motion() {
                assert!(closing.is_none());
                assert!(notices.closing.is_none());
            } else {
                assert!(closing.is_some(), "dismissal must keep the exit frame mounted");
                assert_eq!(notices.closing.as_ref().unwrap().id, first);
            }
            let second = notices.show(
                "New deletion",
                Some(("Undo".into(), NoticeDo::Restore(vec!["second".into()]))),
                cx,
            );
            assert!(notices.card(NOTICE_WIDTH, palette, cx).is_some());
            assert_eq!(notices.closing.as_ref().unwrap().id, second);
            assert!(!notices.dismiss(Some(first), cx));
            assert_eq!(notices.take_action(first, cx), None);
            assert_eq!(
                notices.take_action(second, cx),
                Some(NoticeDo::Restore(vec!["second".into()])),
            );
            assert_eq!(notices.take_action(second, cx), None);
        });
    }

    #[gpui_kit::test]
    fn a_notice_is_no_wider_than_the_composer(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        let text = format!("Deleted “{}”", "Fix the login redirect on the settings page ".repeat(4));
        workspace.update(cx, |workspace, cx| {
            workspace.show_notice(text, None, Duration::from_secs(8), cx);
        });
        for (window, widest) in [(1400., NOTICE_WIDTH), (820., NOTICE_WIDTH)] {
            cx.simulate_resize(size(px(window), px(700.)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let composer = workspace.read_with(cx, |workspace, _| workspace.chat_widths().composer);
            let card = cx.debug_bounds("notice-card").expect("the notice");
            assert!(
                card.size.width <= px(composer.min(widest)),
                "{window}: {:?} over {composer}",
                card.size.width
            );
        }
        let composer = workspace.read_with(cx, |workspace, _| workspace.chat_widths().composer);
        assert!(
            composer < NOTICE_WIDTH,
            "the last window narrows the composer: {composer}"
        );
    }

    #[gpui_kit::test]
    fn a_notice_notifies_its_own_view_and_not_the_workspace(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        let (workspace, cx) = workspace(cx);
        cx.run_until_parked();
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        let workspace_notifies = Rc::new(Cell::new(0));
        let notice_notifies = Rc::new(Cell::new(0));
        let _watch = cx.update(|_, cx| {
            let (workspace_seen, notice_seen) = (workspace_notifies.clone(), notice_notifies.clone());
            (
                cx.observe(&workspace, move |_, _| workspace_seen.set(workspace_seen.get() + 1)),
                cx.observe(&notices, move |_, _| notice_seen.set(notice_seen.get() + 1)),
            )
        });

        let id = workspace.update(cx, |workspace, cx| {
            workspace.show_notice("Archived “Fix the build”", None, Duration::from_secs(8), cx)
        });
        assert_eq!(
            notices.read_with(cx, |notices, _| notices.current().map(|notice| notice.text.clone())),
            Some("Archived “Fix the build”".to_string()),
        );
        assert!(notice_notifies.get() > 0, "a new notice notifies the notice view");
        assert_eq!(workspace_notifies.get(), 0, "a new notice leaves the Workspace be");

        notice_notifies.set(0);
        assert!(notices.update(cx, |notices, cx| notices.dismiss(Some(id), cx)));
        assert!(notices.read_with(cx, |notices, _| notices.current().is_none()));
        assert!(notice_notifies.get() > 0, "a dismissal notifies the notice view");
        assert_eq!(workspace_notifies.get(), 0, "a dismissal leaves the Workspace be");
    }

    #[gpui_kit::test]
    fn the_server_notice_shows_under_the_windows_own_and_dismiss_hides_it_until_it_changes(cx: &mut TestAppContext) {
        use nexus_desktop_updates::notice::Shown;
        let (workspace, cx) = workspace(cx);
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        notices.update(cx, |notices, cx| {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            assert!(
                notices.server_card(NOTICE_WIDTH, palette, cx).is_none(),
                "no notice is posted"
            );
            let posted = Shown {
                text: "This version of Nexus (0.11.3) must be updated to 0.11.4 or later.".into(),
                url: "https://nexus.inc/download".into(),
                required: true,
            };
            notices.set_server(Some(posted.clone()), cx);
            assert_eq!(notices.server_on_screen(), Some(&posted));
            assert!(notices.server_card(NOTICE_WIDTH, palette, cx).is_some());
            // Dismiss hides it until it changes.
            notices.dismiss_server(cx);
            assert_eq!(notices.server_on_screen(), None);
            notices.set_server(Some(posted.clone()), cx);
            assert_eq!(notices.server_on_screen(), None);
            let changed = Shown {
                text: "Nexus 0.11.5 is out.".into(),
                required: false,
                ..posted
            };
            notices.set_server(Some(changed.clone()), cx);
            assert_eq!(notices.server_on_screen(), Some(&changed));
            // The window's own notice goes first.
            notices.show("Archived “Fix the build”", None, cx);
            assert_eq!(notices.server_on_screen(), None);
            assert!(notices.card(NOTICE_WIDTH, palette, cx).is_some());
            // A withdrawn or broken file clears it.
            notices.set_server(None, cx);
            assert!(notices.server.is_none());
        });
    }

    #[gpui_kit::test]
    fn the_gateway_notice_shows_under_the_windows_own_and_over_the_bucket_notice(cx: &mut TestAppContext) {
        use crate::services::client_notices::{ClientNotice, Severity};
        let (workspace, cx) = workspace(cx);
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        notices.update(cx, |notices, cx| {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            let notice = |id: &str, severity, dismissed| ClientNotice {
                id: id.into(),
                severity,
                title: "Update now".into(),
                message: "This version fixes a bug.".into(),
                url: Some("https://nexus.inc/download".into()),
                dismissed,
            };
            assert!(
                notices.client_card(NOTICE_WIDTH, palette, cx).is_none(),
                "no notice is sent"
            );
            notices.set_client(
                vec![
                    notice("ntc_a", Severity::Info, false),
                    notice("ntc_b", Severity::Critical, false),
                ],
                cx,
            );
            assert_eq!(
                notices.client_on_screen().map(|notice| notice.id.as_str()),
                Some("ntc_b")
            );
            assert!(notices.client_card(NOTICE_WIDTH, palette, cx).is_some());
            // The bucket notice gives way to it.
            notices.set_server(
                Some(nexus_desktop_updates::notice::Shown {
                    text: "Nexus 0.11.5 is out.".into(),
                    url: "https://nexus.inc/download".into(),
                    required: false,
                }),
                cx,
            );
            assert!(notices.card(NOTICE_WIDTH, palette, cx).is_none());
            assert!(notices.client_card(NOTICE_WIDTH, palette, cx).is_some());
            // The window's own notice goes first.
            notices.show("Archived “Fix the build”", None, cx);
            assert!(notices.client_on_screen().is_none());
            let id = notices.current().unwrap().id;
            assert!(notices.dismiss(Some(id), cx));
            // Dismiss takes it away at once and the next one shows.
            notices.motion = Default::default();
            notices.dismiss_client("ntc_b", cx);
            assert_eq!(
                notices.client_on_screen().map(|notice| notice.id.as_str()),
                Some("ntc_a")
            );
            notices.dismiss_client("ntc_a", cx);
            assert!(notices.client_on_screen().is_none());
            assert!(notices.client_card(NOTICE_WIDTH, palette, cx).is_none());
        });
    }

    #[gpui_kit::test]
    fn the_held_session_notice_follows_the_role_and_a_dismiss_for_this_organization(cx: &mut TestAppContext) {
        use crate::services::held_sessions::{Encryption, Feed, HoldNotice, Kind};
        let (workspace, cx) = workspace(cx);
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        notices.update(cx, |notices, cx| {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            let notice = |personal, admin_chose| HoldNotice {
                personal,
                held_from: Some(1_800_000_000_000),
                waiting: true,
                admin_chose,
            };
            let company = Feed {
                encryption: Some(Encryption {
                    end_to_end: None,
                    notice: Some(notice(false, false)),
                }),
                ..Feed::default()
            };
            notices.set_held(company.clone(), cx);
            assert!(notices.held_on_screen().is_none(), "no organization yet");
            notices.set_held_scope(Some(("org_1".into(), true)), cx);
            assert_eq!(notices.held_on_screen().unwrap().0.kind, Kind::Decide);
            assert!(notices.held_card(NOTICE_WIDTH, palette, cx).is_some());
            notices.set_held_scope(Some(("org_1".into(), false)), cx);
            let (shown, key) = notices.held_on_screen().unwrap();
            assert_eq!(shown.kind, Kind::Inform);
            assert!(held::text(&shown).ends_with("Nexus servers store none of their sessions."));
            // Dismissed here for this organization: gone. Another organization still sees its own.
            notices.set_held(
                Feed {
                    dismissed: [key].into(),
                    ..company.clone()
                },
                cx,
            );
            assert!(notices.held_on_screen().is_none());
            notices.set_held_scope(Some(("org_2".into(), false)), cx);
            assert!(notices.held_on_screen().is_some());
            // An admin kept end-to-end encryption: nothing, for anyone.
            notices.set_held(
                Feed {
                    encryption: Some(Encryption {
                        end_to_end: Some(true),
                        notice: Some(notice(false, true)),
                    }),
                    ..Feed::default()
                },
                cx,
            );
            assert!(notices.held_on_screen().is_none());
            // A personal account, with the privacy policy.
            notices.set_held(
                Feed {
                    encryption: Some(Encryption {
                        end_to_end: None,
                        notice: Some(notice(true, false)),
                    }),
                    ..Feed::default()
                },
                cx,
            );
            assert_eq!(notices.held_on_screen().unwrap().0.kind, Kind::Personal);
            // The window's own notice goes first.
            notices.show("Archived “Fix the build”", None, cx);
            assert!(notices.held_on_screen().is_none());
        });
    }

    #[gpui_kit::test]
    fn the_action_press_reaches_the_window_as_an_event(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx);
        let notices = workspace.read_with(cx, |workspace, _| workspace.notices.clone());
        workspace.update(cx, |workspace, cx| {
            workspace.show_delete_warning("dirty".into(), "Dirty worktree".into(), cx);
        });
        let warning = notices.read_with(cx, |notices, _| notices.current().unwrap().id);
        notices.update(cx, |_, cx| cx.emit(NoticeEvent::Act(warning)));
        cx.run_until_parked();
        let confirmation = notices.read_with(cx, |notices, _| notices.current().unwrap().clone());
        assert_ne!(confirmation.id, warning);
        assert_eq!(confirmation.action.as_ref().unwrap().0, "Confirm delete");

        // Leaving the organization takes a delete question away, and no other notice.
        workspace.update(cx, |workspace, cx| workspace.dismiss_delete_notice(cx));
        assert!(notices.read_with(cx, |notices, _| notices.current().is_none()));
        let kept = workspace.update(cx, |workspace, cx| {
            workspace.show_notice("Opened it in its app.", None, Duration::from_secs(8), cx)
        });
        workspace.update(cx, |workspace, cx| workspace.dismiss_delete_notice(cx));
        assert_eq!(
            notices.read_with(cx, |notices, _| notices.current().map(|notice| notice.id)),
            Some(kept)
        );
    }
}
