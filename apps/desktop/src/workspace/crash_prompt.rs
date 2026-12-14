//! The prompt after a crash, as the Nexus app's (`crash-prompt.tsx`, Nexus UI's `CrashReportDialog`): once
//! per start and only signed in, the last run's crash (`crash.rs`) is offered to the Nexus team with an optional note.
//! "Do not send" drops it. "Always send" turns on "Send crash and error reports" (Settings, Appearance); with it on, the
//! next crash goes without asking and a short note says so. A send that fails keeps the prompt open to try again.

use crate::workspace::glass::FloatingGround;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::Value;

use super::{Workspace, glyph};
use crate::crash::{self, SeenCrash};
use crate::gateway::Verb;

/// How long the "report went" note stays.
const SENT_NOTE_FOR: Duration = Duration::from_secs(6);
const SENT_NOTE: &str = "Nexus quit unexpectedly last time. A crash report went to the Nexus team.";
const ENDPOINT: &str = nexus_client::diagnostics::FEEDBACK;

/// A crash waiting for the person's answer.
struct Open {
    crash: SeenCrash,
    os_version: String,
    report: Value,
    note: Entity<TextareaState>,
    busy: bool,
    problem: Option<SharedString>,
    details: bool,
}

/// What the prompt asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CrashEvent {
    /// "Send report": the window sends this body and answers with `finished`.
    Send(Value),
}

impl EventEmitter<CrashEvent> for CrashPrompt {}

/// The prompt after a crash, or the note after a send without asking: its own view, which owns the question, the note
/// the person typed and where a send stands. The window finds the crash, sends, and hears back as a `CrashEvent`.
#[derive(Default)]
pub struct CrashPrompt {
    open: Option<Open>,
    sent_note: bool,
    _note_task: Option<Task<()>>,
}

/// The words for a failed send (`feedback::failure`), naming crash reports.
fn failure(error: &str) -> SharedString {
    crate::feedback::failure(error, "Crash reports").into()
}

impl CrashPrompt {
    /// The window's prompt, whose send reaches `send_crash_report`.
    pub(super) fn mount(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let prompt = cx.new(|_| Self::default());
        subscriptions.push(
            cx.subscribe_in(&prompt, window, |this, _, event: &CrashEvent, _, cx| match event {
                CrashEvent::Send(body) => this.send_crash_report(body.clone(), cx),
            }),
        );
        prompt
    }

    /// Ask about `crash`, with `problem` under the note when a send without asking failed.
    pub(super) fn ask(
        &mut self,
        crash: SeenCrash,
        os_version: String,
        problem: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("I had just opened a session and…")
                .rows(3)
        });
        let report = crash::report(&crash, &os_version);
        self.open = Some(Open {
            crash,
            os_version,
            report,
            note,
            busy: false,
            problem,
            details: false,
        });
        cx.notify();
    }

    /// The note after a send without asking, for a few seconds.
    pub(super) fn show_sent_note(&mut self, cx: &mut Context<Self>) {
        self.sent_note = true;
        cx.notify();
        self._note_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SENT_NOTE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.sent_note = false;
                cx.notify();
            });
        }));
    }

    /// "Send report": the crash and the note go to the window, once at a time.
    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if open.busy {
            return;
        }
        let note = open.note.read(cx).value().to_string();
        let body = crash::feedback(&open.crash, &open.os_version, &note);
        open.busy = true;
        open.problem = None;
        cx.emit(CrashEvent::Send(body));
        cx.notify();
    }

    /// The send's answer: the prompt closes once it went; a failure stays under the note to try again.
    pub(super) fn finished(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.open = None,
            Err(error) => {
                if let Some(open) = self.open.as_mut() {
                    open.busy = false;
                    open.problem = Some(failure(&error));
                }
            }
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| !open.busy) {
            self.open = None;
            cx.notify();
        }
    }
}

impl Workspace {
    /// Once per start, after the first sign-in: take the last run's crash, then send it or ask.
    pub(super) fn take_crash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static TAKEN: AtomicBool = AtomicBool::new(false);
        if TAKEN.swap(true, Ordering::Relaxed) {
            return;
        }
        self.prompts.crash_task = Some(cx.spawn_in(window, async move |this, cx| {
            // The file and the OS version are read off the UI thread.
            let found = cx
                .background_spawn(async { crash::take().map(|seen| (seen, crash::os_version())) })
                .await;
            let Some((seen, os_version)) = found else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if crate::setup::setting_locks::error_reports(cx) {
                    this.send_crash_unasked(seen, os_version, window, cx);
                } else {
                    let prompt = this.prompts.crash_prompt.clone();
                    prompt.update(cx, |prompt, cx| prompt.ask(seen, os_version, None, window, cx));
                }
            });
        }));
    }

    /// "Send crash and error reports" is on: it goes, and a note says so; a failure asks instead.
    fn send_crash_unasked(
        &mut self,
        crash: SeenCrash,
        os_version: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let body = crash::feedback(&crash, &os_version, "");
        let request = account_gateway.request(Verb::Post, ENDPOINT.into(), Some(body));
        self.prompts.crash_task = Some(cx.spawn_in(window, async move |this, cx| {
            let sent = request.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let prompt = this.prompts.crash_prompt.clone();
                prompt.update(cx, |prompt, cx| match sent {
                    Ok(_) => prompt.show_sent_note(cx),
                    Err(error) => prompt.ask(crash, os_version, Some(failure(&error)), window, cx),
                });
            });
        }));
    }

    /// The prompt's "Send report": send `body`, and tell the prompt how it went.
    fn send_crash_report(&mut self, body: Value, cx: &mut Context<Self>) {
        let prompt = self.prompts.crash_prompt.clone();
        let Some(account_gateway) = self.account_gateway() else {
            prompt.update(cx, |prompt, cx| {
                prompt.finished(Err("Sign in to send a crash report.".into()), cx)
            });
            return;
        };
        let request = account_gateway.request(Verb::Post, ENDPOINT.into(), Some(body));
        self.prompts.crash_task = Some(cx.spawn(async move |_, cx| {
            let sent = request.await;
            let _ = prompt.update(cx, |prompt, cx| prompt.finished(sent.map(|_| ()), cx));
        }));
    }
}

impl Render for CrashPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        if self.sent_note && self.open.is_none() {
            return deferred(
                div().absolute().bottom(px(24.)).left_0().w_full().child(
                    h_flex().w_full().justify_center().child(
                        div()
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .floating_ground(10., palette.pop, true, &palette)
                            .border_1()
                            .border_color(palette.border)
                            .shadow(palette.pop_shadow(palette.border))
                            .text_size(px(13.))
                            .child(SENT_NOTE),
                    ),
                ),
            )
            .with_priority(3)
            .into_any_element();
        }
        let Some(open) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let always = crate::setup::setting_locks::error_reports(cx);
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .text_size(px(13.))
                .when(primary, |button| {
                    button.bg(palette.primary).text_color(palette.primary_foreground)
                })
                .when(!primary, |button| {
                    button
                        .border_1()
                        .border_color(palette.border)
                        .text_color(palette.foreground)
                        .hover(|style| style.bg(palette.hover))
                })
                .when(open.busy, |button| button.opacity(0.6))
                .when(!open.busy, |button| button.cursor_pointer())
                .child(label)
        };
        let dialog = v_flex()
            .id("crash-prompt")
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
            .child(
                h_flex()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.strong)
                            .child("Nexus quit unexpectedly"),
                    )
                    .child(
                        div()
                            .id("crash-close")
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.hover))
                            .child(glyph(Lucide::X, palette.icon))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            )
            .child(div().text_size(px(13.)).text_color(palette.muted).child(
                "Send a crash report so the Nexus team can fix it. It says what failed and where in the Nexus code, \
                 never your chats, code or keys.",
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("What were you doing? (optional)"),
            )
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(palette.border)
                    .text_size(px(13.))
                    .child(Textarea::new(&open.note).appearance(false)),
            )
            .child(
                h_flex()
                    .id("crash-details")
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .child(glyph(
                        if open.details {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        },
                        palette.icon,
                    ))
                    .child("What the report holds")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(open) = this.open.as_mut() {
                            open.details = !open.details;
                            cx.notify();
                        }
                    })),
            )
            .when(open.details, |dialog| {
                dialog.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .bg(palette.background)
                        .font_family("Geist Mono")
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(crash::summary(&open.report)),
                )
            })
            .child(
                h_flex()
                    .id("crash-always")
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if always { palette.primary } else { palette.border })
                            .when(always, |box_| box_.bg(palette.primary))
                            .when(always, |box_| {
                                box_.child(glyph(Lucide::Check, palette.primary_foreground).size(px(10.)))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child("Always send crash reports to the team, with my name and email, without asking"),
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        // A failed save, or the organization's lock, leaves the value as it is; the checkbox shows
                        // the effective one.
                        let on = crate::setup::setting_locks::error_reports(cx);
                        if let Err(error) = crate::setup::setting_locks::save_error_reports(!on, cx) {
                            log::info!("crash reports not changed: {error}");
                        }
                        cx.notify();
                    })),
            )
            .when_some(open.problem.clone(), |dialog, problem| {
                dialog.child(super::feedback_dialog::problem_line("crash:send", problem, palette, cx))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        button("crash-dont-send", "Do not send", false)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    )
                    .child(
                        button("crash-send", if open.busy { "Sending…" } else { "Send report" }, true)
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            );
        deferred(
            div()
                .id("crash-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(palette.scrim)
                .flex()
                .items_center()
                .justify_center()
                .child(dialog),
        )
        .with_priority(3)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::failure;

    #[test]
    fn a_server_without_the_channel_is_named_and_anything_else_is_retried() {
        assert_eq!(
            failure("feedback is not configured on this Gateway (NEXUS_FEEDBACK_SLACK_WEBHOOK_URL)").as_ref(),
            "Crash reports go nowhere on this Gateway yet."
        );
        assert!(failure("Nexus Gateway did not answer in time").contains("try again"));
    }
}
