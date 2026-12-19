//! "Enable Remote control on this computer?" (`nexus_workbench::device_link::consent`), asked by the app itself: after
//! a sign-in, or at the next start, while the person has not answered on this computer. "Not now" keeps no answer and
//! does not ask again in this run. Settings › Devices still asks and changes the answer later.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::device_link::consent::{self, ASK, TITLE};
use nexus_workbench::session_sync::control::Settings;

use super::Workspace;
use crate::pages::ui;

const SIGN_IN_AGAIN: &str = "To turn it on, sign in again first. Nexus asks for a sign-in within the last 18 hours.";

/// How many times, and how far apart, the question looks for Gateway's word on end-to-end encryption.
const GATEWAY_READS: usize = 12;
const GATEWAY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// How often one read looks for the code runner's answer.
const ANSWER_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// "Not now" in this run: the app does not ask by itself again until it starts again.
static DISMISSED: AtomicBool = AtomicBool::new(false);

/// Whether the app asks now: the question is open for this account here, and the person did not put it off in this run.
fn shows(settings: &Settings, dismissed: bool) -> bool {
    !dismissed && consent::asks(settings)
}

/// What the question asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RemoteControlEvent {
    /// The last sign-in is too old for a yes: sign in again.
    SignInAgain,
}

impl EventEmitter<RemoteControlEvent> for RemoteControlPrompt {}

/// The question, as its own view: whether it is open, and where an answer stands.
#[derive(Default)]
pub struct RemoteControlPrompt {
    open: bool,
    /// The last sign-in is recent enough for a yes.
    fresh: bool,
    signed_in_at: Option<i64>,
    projects: Option<nexus_desktop_sessions::code_run::Projects>,
    busy: bool,
    problem: Option<SharedString>,
}

impl RemoteControlPrompt {
    pub(super) fn mount(
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let prompt = cx.new(|_| Self::default());
        subscriptions.push(cx.subscribe_in(
            &prompt,
            window,
            |this, _, event: &RemoteControlEvent, _, cx| match event {
                RemoteControlEvent::SignInAgain => {
                    this.request_sign_out();
                    cx.notify();
                }
            },
        ));
        prompt
    }

    fn not_now(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        DISMISSED.store(true, Ordering::Relaxed);
        self.open = false;
        cx.notify();
    }

    fn enable(&mut self, cx: &mut Context<Self>) {
        let Some(projects) = self.projects.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.problem = None;
        let request = projects.answer_remote_control(true, self.signed_in_at);
        cx.spawn(async move |this, cx| {
            let answer = request
                .await
                .unwrap_or_else(|_| Err("Code sessions did not answer.".into()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => this.open = false,
                    Err(error) => this.problem = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl RemoteControlPrompt {
    /// After a sign-in, and at start once signed in: asks the question when it is open for this account here.
    /// `projects` is the code runner's, and `signed_in_at` when the app last signed in to this Gateway.
    pub(super) fn ask(
        &mut self,
        projects: Option<nexus_desktop_sessions::code_run::Projects>,
        signed_in_at: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if DISMISSED.load(Ordering::Relaxed) {
            return;
        }
        let Some(projects) = projects else {
            return;
        };
        let fresh = consent::sign_in_fresh(signed_in_at, nexus_desktop_services::clock::now_ms());
        cx.spawn(async move |prompt, cx| {
            // Gateway's word on end-to-end encryption comes from the link host just after a sign-in: wait for it.
            let mut settings = None;
            for _ in 0..GATEWAY_READS {
                // Polled, not awaited: the runner's thread never wakes this window's task.
                let mut answer = projects.code_control();
                let read = loop {
                    match answer.try_recv() {
                        Ok(Some(read)) => break read,
                        Ok(None) => cx.background_executor().timer(ANSWER_POLL).await,
                        Err(_) => return,
                    }
                };
                let Ok(read) = read else {
                    return;
                };
                if read.end_to_end.is_some() || read.consent.is_some() || !read.available {
                    settings = Some(read);
                    break;
                }
                cx.background_executor().timer(GATEWAY_WAIT).await;
            }
            let Some(settings) = settings else {
                return;
            };
            let _ = prompt.update(cx, |prompt, cx| {
                if prompt.open || !shows(&settings, DISMISSED.load(Ordering::Relaxed)) {
                    return;
                }
                *prompt = RemoteControlPrompt {
                    open: true,
                    fresh,
                    signed_in_at,
                    projects: Some(projects.clone()),
                    busy: false,
                    problem: None,
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RemoteControlPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        let action = if !self.fresh {
            ui::primary_button("remote-control-sign-in", "Sign in again", palette)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(RemoteControlEvent::SignInAgain)))
        } else if self.busy {
            ui::disabled_button("remote-control-enable", "Enabling…", palette)
        } else {
            ui::primary_button("remote-control-enable", "Enable", palette)
                .on_click(cx.listener(|this, _, _, cx| this.enable(cx)))
        };
        let dialog = v_flex()
            .id("remote-control-prompt")
            .occlude()
            .w(px(460.))
            .max_w(relative(0.94))
            .p(px(20.))
            .gap(px(12.))
            .rounded(px(14.))
            .bg(palette.pop)
            .shadow(palette.pop_shadow(palette.border))
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.strong)
                    .child(TITLE),
            )
            .child(div().text_size(px(13.)).text_color(palette.muted).child(if self.fresh {
                ASK
            } else {
                SIGN_IN_AGAIN
            }))
            .when_some(self.problem.clone(), |dialog, problem| {
                dialog.child(div().text_size(px(12.)).text_color(palette.destructive).child(problem))
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        ui::ghost_button("remote-control-not-now", "Not now", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.not_now(cx))),
                    )
                    .child(action),
            );
        deferred(
            div()
                .id("remote-control-overlay")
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
    use super::{Settings, shows};

    fn settings(consent: Option<bool>) -> Settings {
        Settings {
            available: true,
            enabled: false,
            reason: None,
            presence: None,
            pairing: None,
            controllers: Vec::new(),
            asks: Vec::new(),
            link: None,
            consent,
            server: None,
            end_to_end: Some(false),
            same_network: false,
        }
    }

    #[test]
    fn the_app_asks_once_while_there_is_no_answer_and_never_once_there_is_one() {
        let open = settings(None);
        assert!(shows(&open, false), "no answer here: the app asks");
        assert!(!shows(&open, true), "after Not now: not again in this run");
        assert!(!shows(&settings(Some(false)), false), "answered no");
        assert!(!shows(&settings(Some(true)), false), "answered yes");
        let unavailable = Settings {
            available: false,
            ..settings(None)
        };
        assert!(!shows(&unavailable, false), "Remote control cannot run here");
        for (end_to_end, why) in [
            (Some(true), "an end-to-end organization stays sealed"),
            (None, "Gateway not asked yet"),
        ] {
            let sealed = Settings {
                end_to_end,
                ..settings(None)
            };
            assert!(!shows(&sealed, false), "{why}");
        }
    }
}
