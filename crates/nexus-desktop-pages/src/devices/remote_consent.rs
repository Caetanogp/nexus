//! "Enable Remote control on this computer?" (`nexus_workbench::device_link::consent`): asked once per account here.
//! Nothing goes to Gateway's session server before a yes. A yes needs a sign-in within the last 18 hours, so a stale
//! one first asks the person to sign in again. The answer stays on this computer.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::device_link::consent;
use nexus_workbench::session_sync::control::Settings;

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

/// Whether the question shows: Remote control is available, and the person has not said yes here. It shows by itself
/// until the first answer; after a no, only when the person turns the switch on (`reopened`).
pub(super) fn ask(settings: &Settings, reopened: bool, fresh: bool) -> Ask {
    let open = settings.consent.is_none() || reopened;
    if !settings.available || settings.consent == Some(true) || !open {
        Ask::Hidden
    } else if fresh {
        Ask::Question
    } else {
        Ask::SignInAgain
    }
}

/// Whether turning the switch on must go through the question first.
pub(super) fn switch_asks(settings: &Settings, enabling: bool) -> bool {
    enabling && settings.consent != Some(true)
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

    /// The question's card, when it shows.
    pub(super) fn render_remote_consent(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Load::Ready(settings) = &self.phone_control else {
            return None;
        };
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
    use super::{Ask, Settings, ask, switch_asks};

    fn settings(available: bool, consent: Option<bool>) -> Settings {
        Settings {
            available,
            enabled: false,
            reason: None,
            presence: None,
            pairing: None,
            controllers: Vec::new(),
            link: None,
            consent,
        }
    }

    #[test]
    fn the_question_shows_once_until_the_person_turns_the_switch_on_again() {
        assert_eq!(ask(&settings(false, None), false, true), Ask::Hidden, "unavailable");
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
    }
}
