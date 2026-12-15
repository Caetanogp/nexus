//! The feedback dialog, as Nexus UI's (`FeedbackProvider` in `components/nexus-ui/feedback.tsx`), over the window. The
//! tray's Send Feedback… and Help › Send Feedback… (macOS) open it (`windows.rs`). Bug, Idea or Other, a message of
//! up to 4,000 characters, Cancel and Send; Ctrl+Enter (⌘↩ on macOS) sends from the text box. What the person typed
//! stays when the dialog closes or the send fails, and clears once it went. The words and the body are
//! `services/feedback.rs`'s.
//!
//! The dialog is its own view (`FeedbackDialog`), held by `Overlay::Feedback` with the window's hold on what it says
//! (`FeedbackOpen`), so closing the overlay drops both. It owns the form's state and tells the window with a
//! `FeedbackEvent`: close, the draft as typed (kept in `FeedbackSlot` for the next open) and send. The window sends
//! and answers through `finished`.

use crate::workspace::glass::FloatingGround;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{View, Workspace, glyph};
use crate::feedback::{self, Kind};
use crate::gateway::Verb;
use crate::pages::ui;
use crate::palette::Palette;

const ENDPOINT: &str = nexus_client::diagnostics::FEEDBACK;

/// Why a send failed, under the message: a channel no one set up on this Gateway is a quiet line nobody in the app can
/// fix; any other failure is the red ✕ and the words, worth another try. The crash prompt shares it.
pub(super) fn problem_line(key: &'static str, problem: SharedString, palette: Palette, cx: &App) -> AnyElement {
    if feedback::unset(&problem) {
        return crate::setup::quiet::info_line(key, Lucide::Info, problem, palette, cx).into_any_element();
    }
    h_flex()
        .items_start()
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(palette.foreground)
        .child(
            div().flex_none().child(
                gpui_kit::component::Icon::new(Lucide::X)
                    .size(px(16.))
                    .text_color(palette.status_failed),
            ),
        )
        .child(div().flex_1().min_w(px(0.)).child(problem))
        .into_any_element()
}

/// What the person left in the form, for the next time it opens.
#[derive(Default)]
pub(super) struct FeedbackDraft {
    kind: Kind,
    message: String,
}

/// What outlives the dialog: the draft, and a send still in flight.
#[derive(Default)]
pub(super) struct FeedbackSlot {
    draft: FeedbackDraft,
    sending: bool,
    _task: Option<Task<()>>,
}

/// What the dialog asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum FeedbackEvent {
    /// Cancel, Done, Esc, or a click outside the dialog.
    Close,
    /// The kind or the message changed.
    Draft { kind: Kind, message: String },
    /// Send: the window sends it, and answers with `finished`.
    Send { kind: Kind, message: String },
}

impl EventEmitter<FeedbackEvent> for FeedbackDialog {}

/// The open dialog and the hold on what it says (dropped with it).
pub(super) struct FeedbackOpen {
    pub(super) entity: Entity<FeedbackDialog>,
    _events: Subscription,
}

impl FeedbackOpen {
    fn new(
        draft: &FeedbackDraft,
        email: Option<String>,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let entity = cx.new(|cx| FeedbackDialog::new(draft, email, busy, window, cx));
        let events = cx.subscribe_in(&entity, window, |this, _, event: &FeedbackEvent, window, cx| {
            this.on_feedback_event(event.clone(), window, cx)
        });
        Self {
            entity,
            _events: events,
        }
    }

    /// An open dialog on an empty form, for the Esc tests.
    #[cfg(test)]
    pub(super) fn sample(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self::new(&FeedbackDraft::default(), None, false, window, cx)
    }
}

/// The form: the kind, the message, and where a send stands.
pub(super) struct FeedbackDialog {
    kind: Kind,
    text: Entity<TextareaState>,
    /// The message's length in characters, for the counter and Send.
    chars: usize,
    empty: bool,
    busy: bool,
    sent: bool,
    problem: Option<SharedString>,
    /// The signed-in account's email, for the thanks; none when nobody is signed in, and then nothing sends.
    email: Option<String>,
    signed_in: bool,
    _typing: Subscription,
}

impl FeedbackDialog {
    fn new(
        draft: &FeedbackDraft,
        email: Option<String>,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = draft.kind;
        let text = cx.new(|cx| TextareaState::new(window, cx).placeholder(kind.placeholder()).rows(6));
        if !draft.message.is_empty() {
            text.update(cx, |state, cx| state.set_value(draft.message.clone(), window, cx));
        }
        let typing = cx.subscribe_in(
            &text,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let value = state.read(cx).value().to_string();
                    // The text box's `maxLength`: a longer paste is cut to the bound.
                    if let Some(cut) = feedback::bounded(&value) {
                        state.update(cx, |state, cx| state.set_value(cut, window, cx));
                    }
                    let value = state.read(cx).value();
                    this.chars = value.chars().count();
                    this.empty = value.trim().is_empty();
                    let message = value.to_string();
                    cx.emit(FeedbackEvent::Draft {
                        kind: this.kind,
                        message,
                    });
                    cx.notify();
                }
                InputEvent::PressEnter { secondary: true, .. } => this.send(cx),
                _ => {}
            },
        );
        Self {
            kind,
            chars: draft.message.chars().count(),
            empty: draft.message.trim().is_empty(),
            text,
            busy,
            sent: false,
            problem: None,
            signed_in: email.is_some(),
            email,
            _typing: typing,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |state, cx| state.focus(window, cx));
    }

    fn pick_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        self.text
            .update(cx, |state, cx| state.set_placeholder(kind.placeholder(), window, cx));
        let message = self.text.read(cx).value().to_string();
        cx.emit(FeedbackEvent::Draft { kind, message });
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(FeedbackEvent::Close);
    }

    /// Send: the form asks its window, once, for a non-empty message.
    fn send(&mut self, cx: &mut Context<Self>) {
        let message = self.text.read(cx).value().to_string();
        if self.busy || message.trim().is_empty() || !self.signed_in {
            return;
        }
        self.busy = true;
        self.problem = None;
        cx.emit(FeedbackEvent::Send {
            kind: self.kind,
            message,
        });
        cx.notify();
    }

    /// The send's answer: the form becomes the thanks once it went; a failure stays under the message.
    pub(super) fn finished(&mut self, result: Result<(), SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(()) => {
                self.sent = true;
                self.text.update(cx, |state, cx| state.set_value("", window, cx));
                self.chars = 0;
                self.empty = true;
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
    }
}

impl Workspace {
    /// Send Feedback…: open the dialog on its form, the message as the person left it.
    pub(crate) fn open_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_local() {
            return;
        }
        let email = self.org_scope.account(cx).map(|account| account.email.clone());
        let slot = &self.prompts.feedback;
        let open = FeedbackOpen::new(&slot.draft, email, slot.sending, window, cx);
        let entity = open.entity.clone();
        self.open_overlay(Overlay::Feedback(open));
        entity.update(cx, |dialog, cx| dialog.focus(window, cx));
        cx.notify();
    }

    /// What the dialog asked for.
    fn on_feedback_event(&mut self, event: FeedbackEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FeedbackEvent::Close => {
                self.overlay.close_feedback();
                cx.notify();
            }
            FeedbackEvent::Draft { kind, message } => self.prompts.feedback.draft = FeedbackDraft { kind, message },
            FeedbackEvent::Send { kind, message } => self.send_feedback(kind, message, window, cx),
        }
    }

    /// The screen the person is on, as Nexus UI's route for it (`feedback::screen_of`): never a chat's title or id.
    fn feedback_screen(&self, cx: &App) -> Option<String> {
        let org = self.org_scope.account(cx).map(|account| account.org.clone())?;
        let path = match &self.view {
            View::Chat if self.open_chat.head(cx).id().is_some() => format!("/app/{org}/sessions/:id"),
            View::Chat => format!("/app/{org}"),
            View::Code(_) | View::Pull(_) => format!("/app/{org}/sessions/:id"),
            View::NewCode => format!("/app/{org}/sessions"),
            View::TeamSessions => format!("/app/{org}/team/sessions"),
            View::Library => format!("/app/{org}/library"),
            View::Inbox => format!("/app/{org}/notifications"),
            View::Docs => "/docs".into(),
            View::Issues => format!("/app/{org}/issues"),
            View::Models => format!("/app/{org}/models"),
            // The desktop's own page: Nexus UI has no route for it.
            View::Resources(_) => "/resources".into(),
            View::Bot(_) => format!("/app/{org}/bots/:id"),
            View::Page(id) | View::Settings(super::settings_view::SettingsSection::Page(id)) => {
                format!("/app/{org}/{}", id.web_path())
            }
            View::Settings(super::settings_view::SettingsSection::ApiKeys) => format!("/app/{org}/settings/api-keys"),
            View::Settings(_) => format!("/app/{org}/settings/preferences"),
        };
        Some(feedback::screen_of(&path))
    }

    /// Send: the kind, the message, the screen and this build. The answer goes to the dialog if it is still open;
    /// a send that went clears the draft either way.
    fn send_feedback(&mut self, kind: Kind, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.account_gateway() else {
            return;
        };
        let screen = self.feedback_screen(cx);
        self.prompts.feedback.sending = true;
        self.prompts.feedback._task = Some(cx.spawn_in(window, async move |this, cx| {
            // The OS version is read once, off the UI thread.
            let os_version = cx.background_spawn(async { crate::crash::os_version() }).await;
            let body = feedback::body(kind, &message, screen, &os_version);
            let sent = gateway.request(Verb::Post, ENDPOINT.into(), Some(body)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.prompts.feedback.sending = false;
                let result = match sent {
                    Ok(_) => {
                        this.prompts.feedback.draft = FeedbackDraft::default();
                        Ok(())
                    }
                    Err(error) => Err(SharedString::from(feedback::failure(
                        &error,
                        "Feedback and crash reports",
                    ))),
                };
                if let Some(open) = this.overlay.feedback() {
                    open.entity.update(cx, |dialog, cx| dialog.finished(result, window, cx));
                }
                cx.notify();
            });
        }));
    }

    /// The dialog over the window, while it is open.
    pub(super) fn render_feedback(&self) -> Option<AnyElement> {
        let open = self.overlay.feedback()?;
        Some(deferred(open.entity.clone()).with_priority(3).into_any_element())
    }
}

impl Render for FeedbackDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let head = |title: &'static str| {
            h_flex()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.strong)
                        .child(title),
                )
                .child(
                    div()
                        .id("feedback-close")
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .child(glyph(Lucide::X, palette.icon))
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                )
        };
        let note = |text: String| div().text_size(px(13.)).text_color(palette.muted).child(text);
        let dialog = v_flex()
            .id("feedback-dialog")
            .occlude()
            .w(px(460.))
            .max_w(relative(0.94))
            .p(px(20.))
            .gap(px(12.))
            .rounded(px(14.))
            .floating_ground(14., palette.pop, false, &palette)
            .shadow(palette.pop_shadow(palette.border))
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }));
        let dialog = if self.sent {
            let email = self.email.as_deref();
            dialog
                .child(head(feedback::SENT_TITLE))
                .child(note(feedback::sent_note(email)))
                .child(
                    h_flex().justify_end().child(
                        ui::primary_button("feedback-done", "Done", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
                )
        } else {
            let text = &self.text;
            let can_send = !self.busy && !self.empty && self.signed_in;
            let send_label = if self.busy { "Sending…" } else { "Send" };
            dialog
                .child(head(feedback::TITLE))
                .child(note(feedback::NOTE.into()))
                .child(h_flex().child(ui::tabs(palette).children(Kind::ALL.map(|kind| {
                    ui::tab(
                        ("feedback-kind", kind as usize),
                        kind.label(),
                        kind == self.kind,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_kind(kind, window, cx)))
                }))))
                .child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(palette.border)
                        .text_size(px(13.))
                        .child(Textarea::new(text).appearance(false).disabled(self.busy)),
                )
                .children(
                    feedback::count(self.chars)
                        .map(|count| div().text_size(px(12.)).text_color(palette.faint).child(count)),
                )
                .child(div().text_size(px(12.)).text_color(palette.faint).child(feedback::HINT))
                .when_some(self.problem.clone(), |dialog, problem| {
                    dialog.child(problem_line("feedback:send", problem, palette, cx))
                })
                .child(
                    h_flex()
                        .gap(px(8.))
                        .justify_end()
                        .child(
                            ui::button("feedback-cancel", "Cancel", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                        )
                        .child(if can_send {
                            ui::primary_button("feedback-send", send_label, palette)
                                .on_click(cx.listener(|this, _, _, cx| this.send(cx)))
                        } else {
                            ui::disabled_button("feedback-send", send_label, palette)
                        }),
                )
        };
        div()
            .id("feedback-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(palette.scrim)
            .flex()
            .items_center()
            .justify_center()
            // A click outside closes it, as Nexus UI's dialog; the message stays.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.busy {
                        this.close(cx);
                    }
                }),
            )
            .child(dialog)
    }
}
