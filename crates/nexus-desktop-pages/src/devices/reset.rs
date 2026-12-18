//! A device reset (`GET /v1/devices/reset`): an owner or an admin started it for a person who lost every device and
//! has no recovery key. It waits one hour before the person can claim it.
//!
//! - On a trusted device the page shows a notice with Cancel: the person may not have asked for it. The device signs
//!   the cancel ([`e2e::reset_cancel_message`]).
//! - On a computer that is not trusted, "Have a code from your admin?" claims the reset with the admin's one-time
//!   code (`POST /v1/devices/reset/claim`). The claim registers this computer as the person's new first device, and
//!   its key is kept as a registration keeps it: in the keychain, then session sync takes it up.

use nexus_client::devices::{self as routes, Reset};

use super::view::{outcome_line, text_field, warning_banner};
use super::*;

/// The open reset, and its Cancel or claim.
pub(super) struct ResetState {
    pub(super) reset: Option<Reset>,
    pub(super) code: Entity<InputState>,
    pub(super) busy: bool,
    pub(super) outcome: Outcome,
}

impl ResetState {
    pub(super) fn new(code: Entity<InputState>) -> ResetState {
        ResetState {
            reset: None,
            code,
            busy: false,
            outcome: None,
        }
    }
}

/// What the page shows for a reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResetView {
    Hidden,
    /// On a trusted device: the notice and Cancel.
    Notice,
    /// On a computer that is not trusted: the claim, open once the hold has passed.
    Claim {
        ready: bool,
    },
}

pub(super) fn reset_view(reset: Option<&Reset>, trusted_here: bool, now: i64) -> ResetView {
    match reset.filter(|reset| reset.is_open()) {
        None => ResetView::Hidden,
        Some(_) if trusted_here => ResetView::Notice,
        Some(reset) => ResetView::Claim {
            ready: reset.is_ready(now),
        },
    }
}

/// A time on this computer's clock, as people read it: "Dec 18, 14:05".
pub(super) fn local_time(at_ms: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_millis_opt(at_ms)
        .single()
        .map(|at| at.format("%b %-d, %H:%M").to_string())
        .unwrap_or_default()
}

/// The notice on a trusted device.
pub(super) fn notice_text(reset: &Reset) -> String {
    format!("It is ready at {}. Not you? Cancel it.", local_time(reset.ready_at))
}

/// The claim's line before and after the hold.
pub(super) fn claim_text(reset: &Reset, ready: bool) -> String {
    if ready {
        "Enter the code your admin gave you. This computer becomes your trusted device, and you approve your other \
         devices from it."
            .into()
    } else {
        format!(
            "An admin started a reset of your devices. Enter their code after {}.",
            local_time(reset.ready_at)
        )
    }
}

impl DevicesPage {
    /// Reads the open reset. An older Gateway (404) or a failed read shows none.
    pub(super) fn load_reset(&mut self, cx: &mut Context<Self>) {
        let request = self.ctx.gateway.request_typed(Verb::Get, routes::RESET.into(), None);
        fetch(cx, request, |this, answer, _| {
            if let Ok(value) = answer {
                this.reset.reset = routes::open_reset(&value);
            }
        });
    }

    /// Cancel the open reset with this trusted device's signature.
    pub(super) fn cancel_reset(&mut self, cx: &mut Context<Self>) {
        let (Load::Ready(key), Some(me), Some(reset)) = (&self.key, self.me(), &self.reset.reset) else {
            return;
        };
        if self.reset.busy || me.state != "trusted" {
            return;
        }
        let signature = match e2e::reset_cancel_message(&reset.id) {
            Ok(message) => e2e::b64u(&key.key.sign(&message)),
            Err(error) => {
                self.reset.outcome = Some((format!("The reset wasn't canceled: {error}"), true));
                cx.notify();
                return;
            }
        };
        let body = json!({ "resetId": reset.id, "deviceId": me.id, "signature": signature });
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Post, routes::RESET_CANCEL.into(), Some(body));
        self.reset.busy = true;
        self.reset.outcome = None;
        fetch(cx, request, |this, answer, cx| {
            this.reset.busy = false;
            this.reset.outcome = Some(match answer {
                Ok(_) => {
                    this.reset.reset = None;
                    ("The reset is canceled. Your devices stay as they are.".into(), false)
                }
                Err(error) => (format!("The reset wasn't canceled: {}", routes::refusal(&error)), true),
            });
            this.load_reset(cx);
        });
        cx.notify();
    }

    /// Claim the open reset with the admin's code. A key Gateway lists already (pending, expired or revoked) is
    /// replaced by a new one first, as Start again does: the claim registers keys Gateway does not know.
    pub(super) fn claim_reset(&mut self, cx: &mut Context<Self>) {
        let Some(reset) = self.reset.reset.clone() else {
            return;
        };
        let code = self.reset.code.read(cx).value().trim().to_string();
        if self.reset.busy || code.is_empty() || !matches!(self.key, Load::Ready(_)) {
            return;
        }
        let name = Some(self.name.read(cx).value().trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(crate::computer_name::desktop_label);
        let listed = self.me().is_some();
        let gateway_url = self.ctx.gateway.url().to_string();
        let gateway = self.ctx.gateway.clone();
        self.reset.busy = true;
        self.reset.outcome = None;
        cx.spawn(async move |this, cx| {
            let key = if listed {
                off_thread(move || {
                    forget(&gateway_url)?;
                    load_or_create(&gateway_url).map(|(key, _)| Some(key))
                })
                .await
            } else {
                Ok(None)
            };
            let new_key = match key {
                Ok(key) => key,
                Err(error) => {
                    this.update(cx, |page, cx| {
                        page.reset.busy = false;
                        page.reset.outcome = Some((format!("The reset wasn't claimed: {error}"), true));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            let Ok(Some(request)) = this.update(cx, |page, cx| {
                if let Some(key) = new_key {
                    page.key = Load::Ready(Key::new(key));
                    page.key_changed(cx);
                }
                let Load::Ready(key) = &page.key else { return None };
                let body = json!({
                    "resetId": reset.id,
                    "claimCode": code,
                    "name": name,
                    "encryptionKey": key.encryption_key,
                    "signingKey": key.signing_key,
                });
                Some(gateway.request_typed(Verb::Post, routes::RESET_CLAIM.into(), Some(body)))
            }) else {
                return;
            };
            let answer = request.await;
            this.update(cx, |page, cx| {
                page.reset.busy = false;
                match answer {
                    Ok(_) => {
                        page.reset.reset = None;
                        page.reset.outcome = Some((
                            "This computer is your trusted device now. Approve your other devices from here.".into(),
                            false,
                        ));
                        // Session sync reads the list again and takes up this key as the person's first device.
                        page.key_changed(cx);
                    }
                    Err(error) => {
                        page.reset.outcome =
                            Some((format!("The reset wasn't claimed: {}", routes::refusal(&error)), true))
                    }
                }
                page.load(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The reset's card, at the top of the page while one is open.
    pub(super) fn render_reset(&self, trusted_here: bool, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let outcome = self
            .reset
            .outcome
            .as_ref()
            .map(|(text, error)| outcome_line(text, *error, p));
        let reset = self.reset.reset.as_ref();
        let card = match (reset_view(reset, trusted_here, now_ms()), reset) {
            (ResetView::Notice, Some(reset)) => {
                let cancel = if self.reset.busy {
                    ui::disabled_button("devices-reset-cancel", "Canceling…", p)
                } else {
                    ui::danger_button("devices-reset-cancel", "Cancel reset", p)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_reset(cx)))
                };
                v_flex()
                    .gap(px(8.))
                    .child(warning_banner(
                        "An admin started a reset of your devices.",
                        notice_text(reset),
                        p,
                    ))
                    .child(h_flex().justify_end().child(cancel))
            }
            (ResetView::Claim { ready }, Some(reset)) => {
                let claim = if self.reset.busy {
                    ui::disabled_button("devices-reset-claim", "Claiming…", p)
                } else if ready {
                    ui::primary_button("devices-reset-claim", "Use code", p)
                        .on_click(cx.listener(|this, _, _, cx| this.claim_reset(cx)))
                } else {
                    ui::disabled_button("devices-reset-claim", "Use code", p)
                };
                v_flex().child(ui::group_head("Have a code from your admin?", p)).child(
                    ui::card_frame(p).child(
                        v_flex()
                            .gap(px(10.))
                            .p(px(16.))
                            .child(ui::setting_detail(claim_text(reset, ready), p))
                            .child(h_flex().gap(px(8.)).child(text_field(&self.reset.code, p)).child(claim)),
                    ),
                )
            }
            _ => v_flex(),
        };
        if reset.is_none() && outcome.is_none() {
            return None;
        }
        Some(card.children(outcome).mb(px(8.)))
    }
}

#[cfg(test)]
mod tests {
    use super::{ResetView, claim_text, notice_text, reset_view};
    use nexus_client::devices::reset;
    use serde_json::json;

    fn waiting(ready_at: i64) -> nexus_client::devices::Reset {
        reset(&json!({ "id": "dr_1", "state": "waiting", "readyAt": ready_at })).expect("reset")
    }

    #[test]
    fn a_trusted_device_sees_the_notice_and_another_computer_the_claim() {
        let open = waiting(1_000);
        assert_eq!(reset_view(None, true, 0), ResetView::Hidden);
        assert_eq!(reset_view(Some(&open), true, 0), ResetView::Notice);
        assert_eq!(reset_view(Some(&open), false, 999), ResetView::Claim { ready: false });
        assert_eq!(reset_view(Some(&open), false, 1_000), ResetView::Claim { ready: true });
        let mut closed = open.clone();
        closed.state = "canceled".into();
        assert_eq!(reset_view(Some(&closed), false, 2_000), ResetView::Hidden);
    }

    #[test]
    fn the_texts_name_the_time_and_the_way_out() {
        let open = waiting(1_000);
        assert!(notice_text(&open).starts_with("It is ready at "));
        assert!(notice_text(&open).ends_with("Not you? Cancel it."));
        assert!(claim_text(&open, false).contains("after"));
        assert!(claim_text(&open, true).starts_with("Enter the code"));
    }
}
