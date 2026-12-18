//! "Enable Remote control on this computer?" (`nexus_workbench::device_link::consent`): asked once per account here.
//! Nothing goes to Gateway's session server before a yes. A yes needs a sign-in within the last 18 hours, so a stale
//! one first asks the person to sign in again. The answer stays on this computer.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::device_link::consent;
use nexus_workbench::session_sync::control::Settings;
use nexus_workbench::session_sync::control_ask::ControllerAnswer;

use super::{DevicesPage, Load, palette, ui};

use consent::{ASK, TITLE};
const SIGN_IN_AGAIN: &str = "To turn it on, sign in again first. Nexus asks for a sign-in within the last 18 hours.";

/// What the page shows for the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    Hidden,
    /// The question, with Enable and Not now.
    Question,
    /// The question, with a sign-in first: the last one is too old.
    SignInAgain,
}

/// The prompt's state on the page.
#[derive(Default)]
pub(super) struct Prompt {
    /// The person turned the switch on after a no: the question shows again.
    pub reopened: bool,
    pub busy: bool,
    pub error: Option<String>,
}

/// Whether the question shows: Remote control is available, the organization does not keep end-to-end encrypted
/// sessions, and the person has not said yes here. It shows by itself until the first answer; after a no, only when
/// the person turns the switch on (`reopened`).
pub(super) fn ask(settings: &Settings, reopened: bool, fresh: bool) -> Ask {
    let open = settings.consent.is_none() || reopened;
    let end_to_end = settings.end_to_end == Some(true);
    if !settings.available || end_to_end || settings.consent == Some(true) || !open {
        Ask::Hidden
    } else if fresh {
        Ask::Question
    } else {
        Ask::SignInAgain
    }
}

const END_TO_END: &str =
    "Your organization keeps sessions end-to-end encrypted, so Remote control stays on the encrypted path.";

/// The session server's refusal while this device waits for an approval in an organization that approves new
/// devices. Nothing on this computer is deleted: it serves again once a trusted device approves it.
pub(super) const APPROVAL_REQUIRED: &str = "Approve this device from one of your trusted devices. Your organization \
                                            requires approval for new devices.";

/// The Remote control panel's line for the session server: why an end-to-end organization stays on the encrypted
/// path, and after a yes where the sessions are. None while it connects, or when it is down for a moment.
pub(super) fn server_line(settings: &Settings) -> Option<&'static str> {
    if settings.end_to_end == Some(true) {
        return Some(END_TO_END);
    }
    if settings.consent != Some(true) {
        return None;
    }
    match settings.server.as_deref()? {
        "up" => Some("Nexus Gateway holds this computer's sessions for your signed-in devices."),
        "refused:end_to_end_org" => Some(END_TO_END),
        "refused:device_approval_required" => Some(APPROVAL_REQUIRED),
        "store_full" => Some(
            "Nexus Gateway's session store is full. New history stays on this computer and does not reach your \
             other devices.",
        ),
        _ => None,
    }
}

/// Whether turning the switch on must go through the question first: never in an end-to-end organization.
pub(super) fn switch_asks(settings: &Settings, enabling: bool) -> bool {
    enabling && settings.end_to_end != Some(true) && settings.consent != Some(true)
}

impl DevicesPage {
    fn signed_in_at(&self) -> Option<i64> {
        crate::paths::signed_in_at(self.ctx.gateway.url())
    }

    fn sign_in_fresh(&self) -> bool {
        consent::sign_in_fresh(self.signed_in_at(), super::now_ms())
    }

    pub(super) fn answer_remote_control(&mut self, accept: bool, cx: &mut Context<Self>) {
        if self.remote_consent.busy {
            return;
        }
        let Some(commands) = (self.ctx.code)(cx).projects else {
            return;
        };
        self.remote_consent.busy = true;
        self.remote_consent.error = None;
        let request = commands.answer_remote_control(accept, self.signed_in_at());
        cx.spawn(async move |this, cx| {
            let answer = request
                .await
                .unwrap_or_else(|_| Err("Code sessions did not answer.".into()));
            this.update(cx, |page, cx| {
                page.remote_consent.busy = false;
                match answer {
                    Ok(settings) => {
                        page.remote_consent.reopened = false;
                        page.phone_control = Load::Ready(settings);
                    }
                    Err(error) => page.remote_consent.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The person's answer about one of their devices that controls, or asks to control, this computer.
    pub(super) fn answer_controller(&mut self, device_id: String, answer: ControllerAnswer, cx: &mut Context<Self>) {
        let Some(commands) = (self.ctx.code)(cx).projects else {
            return;
        };
        let request = commands.answer_controller(device_id, answer);
        cx.spawn(async move |this, cx| {
            let answer = request
                .await
                .unwrap_or_else(|_| Err("Code sessions did not answer.".into()));
            this.update(cx, |page, cx| {
                match answer {
                    Ok(settings) => page.phone_control = Load::Ready(settings),
                    Err(error) => page.remote_consent.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The question's card, when it shows, or the session server's line after a yes.
    pub(super) fn render_remote_consent(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Load::Ready(settings) = &self.phone_control else {
            return None;
        };
        if let Some(line) = server_line(settings) {
            let p = palette(cx);
            let full = settings.server.as_deref() == Some("store_full");
            let detail = ui::setting_detail(line, p).when(full, |detail| detail.text_color(p.waiting()));
            return Some(v_flex().child(detail));
        }
        let shown = ask(settings, self.remote_consent.reopened, self.sign_in_fresh());
        if shown == Ask::Hidden {
            return None;
        }
        let p = palette(cx);
        let busy = self.remote_consent.busy;
        let actions = match shown {
            Ask::SignInAgain => h_flex().gap_2().child(
                ui::primary_button("remote-consent-sign-in", "Sign in again", p)
                    .on_click(cx.listener(|this, _, _, _| this.ctx.gateway.sign_out())),
            ),
            _ if busy => h_flex()
                .gap_2()
                .child(ui::disabled_button("remote-consent-enable", "Enabling…", p)),
            _ => h_flex()
                .gap_2()
                .child(
                    ui::ghost_button("remote-consent-later", "Not now", p)
                        .on_click(cx.listener(|this, _, _, cx| this.answer_remote_control(false, cx))),
                )
                .child(
                    ui::primary_button("remote-consent-enable", "Enable", p)
                        .on_click(cx.listener(|this, _, _, cx| this.answer_remote_control(true, cx))),
                ),
        };
        let detail = if shown == Ask::SignInAgain { SIGN_IN_AGAIN } else { ASK };
        Some(
            v_flex()
                .child(
                    ui::card_row()
                        .child(ui::icon_tile(Lucide::ShieldCheck, p))
                        .child(ui::setting_lines(TITLE, detail, p).flex_1())
                        .child(actions),
                )
                .when_some(self.remote_consent.error.clone(), |column, error| {
                    column.child(ui::setting_detail(error, p).text_color(p.waiting()))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{APPROVAL_REQUIRED, Ask, Settings, ask, server_line, switch_asks};

    fn settings(available: bool, consent: Option<bool>) -> Settings {
        Settings {
            available,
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

    fn end_to_end(consent: Option<bool>) -> Settings {
        Settings {
            end_to_end: Some(true),
            ..settings(true, consent)
        }
    }

    #[test]
    fn the_question_shows_once_until_the_person_turns_the_switch_on_again() {
        assert_eq!(ask(&settings(false, None), false, true), Ask::Hidden, "unavailable");
        assert_eq!(
            ask(&end_to_end(None), true, true),
            Ask::Hidden,
            "end-to-end organization"
        );
        assert_eq!(ask(&settings(true, None), false, true), Ask::Question);
        assert_eq!(ask(&settings(true, None), false, false), Ask::SignInAgain);
        assert_eq!(ask(&settings(true, Some(false)), false, true), Ask::Hidden, "said no");
        assert_eq!(
            ask(&settings(true, Some(false)), true, true),
            Ask::Question,
            "switch on after a no"
        );
        assert_eq!(ask(&settings(true, Some(true)), true, true), Ask::Hidden, "said yes");
    }

    #[test]
    fn turning_the_switch_on_asks_until_the_person_said_yes() {
        assert!(switch_asks(&settings(true, None), true));
        assert!(switch_asks(&settings(true, Some(false)), true));
        assert!(!switch_asks(&settings(true, Some(true)), true));
        assert!(!switch_asks(&settings(true, None), false), "turning it off never asks");
        assert!(
            !switch_asks(&end_to_end(None), true),
            "an end-to-end organization stays sealed"
        );
    }

    #[test]
    fn the_panel_says_why_gateway_keeps_the_encrypted_path() {
        let with = |server: &str| Settings {
            server: Some(server.into()),
            ..settings(true, Some(true))
        };
        assert!(server_line(&with("up")).is_some());
        assert!(server_line(&with("refused:end_to_end_org")).is_some_and(|line| line.contains("end-to-end")));
        assert!(server_line(&end_to_end(None)).is_some_and(|line| line.contains("end-to-end")));
        assert!(server_line(&with("store_full")).is_some_and(|line| line.contains("full")));
        assert_eq!(
            server_line(&with("refused:device_approval_required")),
            Some(APPROVAL_REQUIRED),
            "a device that waits for approval says so, not a generic error"
        );
        assert!(APPROVAL_REQUIRED.starts_with("Approve this device from one of your trusted devices."));
        assert_eq!(server_line(&with("down:network")), None, "a short outage says nothing");
        let said_no = Settings {
            consent: Some(false),
            ..with("up")
        };
        assert_eq!(server_line(&said_no), None);
    }
}
