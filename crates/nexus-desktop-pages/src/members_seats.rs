//! Settings › Members: the seats an invitation needs, in an organization whose seats have a limit. The dry run says
//! how many more seats the invitations need. An owner confirms the purchase in a panel and the send buys them
//! (`addSeats`); an admin is told to ask an owner. A real send that still finds no free seat opens the same panel.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::invite_seats::{self as seats, InviteSeats, Step};
use serde_json::{Value, json};

use super::MembersPage;
use crate::palette::Palette;
use crate::{PageId, ui};

/// The card was declined for the seats (`problem("payment_failed")` on Billing).
pub(super) const CARD_DECLINED: &str = "The card was declined. Nothing changed.";

/// A panel over the invite field that waits for an answer.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum SeatAsk {
    /// Buy `need.needed` seats, then send `body` again with `addSeats`.
    Buy {
        body: Value,
        need: InviteSeats,
        who: String,
    },
    /// No one here can add seats: why, and an OK.
    Blocked(&'static str),
    /// The card was declined: the words, and a way to Billing.
    Card,
}

/// What follows a dry run.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Next {
    /// Send `body`.
    Send(Value),
    /// Open a panel; nothing is sent.
    Ask(SeatAsk),
}

/// The step after a dry run that would send `to_send` invitations: `body` is the real send, with its `expect`.
pub(super) fn after_dry_run(answer: &Value, body: Value, can_bill: bool, grant: bool) -> Next {
    let need = seats::dry_run_seats(answer);
    match seats::step(need.as_ref(), can_bill, grant) {
        Step::Send => Next::Send(body),
        Step::Buy(need) => Next::Ask(SeatAsk::Buy {
            body,
            need,
            who: seats::who(&seats::would_invite(answer)),
        }),
        Step::Blocked(why) => Next::Ask(SeatAsk::Blocked(why)),
    }
}

/// The panel a refused send opens, if it is about seats: a 409 that found no free seat (a race), a 403 for an admin
/// who asked to buy, or a declined card.
pub(super) fn after_refusal(error: &nexus_client::Error, body: &Value, can_bill: bool, grant: bool) -> Option<SeatAsk> {
    let nexus_client::Error::Core(core) = error else {
        return None;
    };
    if let Some(need) = seats::shortfall(core) {
        let who = body
            .get("emails")
            .and_then(Value::as_array)
            .map(|emails| {
                emails
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .map(|emails| seats::who(&emails))
            .unwrap_or_else(|| "them".into());
        let mut body = body.clone();
        if let Value::Object(map) = &mut body {
            map.remove("addSeats");
        }
        return Some(match seats::step(Some(&need), can_bill, grant) {
            Step::Buy(need) => SeatAsk::Buy { body, need, who },
            Step::Blocked(why) => SeatAsk::Blocked(why),
            Step::Send => return None,
        });
    }
    match core.code.as_deref() {
        Some(seats::SEATS_NEED_BILLING) => Some(SeatAsk::Blocked(seats::blocked(false, grant))),
        Some(seats::PAYMENT_FAILED) => Some(SeatAsk::Card),
        _ => None,
    }
}

/// The dry run of a send: a 409 has no prices, so the buy panel asks Gateway again for them.
pub(super) fn dry_run_of(body: &Value) -> Value {
    let mut body = body.clone();
    if let Value::Object(map) = &mut body {
        map.remove("addSeats");
        map.remove("expect");
        map.insert("dryRun".into(), json!(true));
    }
    body
}

/// The buy panel with the numbers and prices of a fresh dry run (`answer`). With no answer, or one that needs no
/// seat, the panel keeps the refusal's numbers and says the amount is prorated.
pub(super) fn priced(ask: SeatAsk, answer: Option<&Value>) -> SeatAsk {
    match (ask, answer.and_then(seats::dry_run_seats)) {
        (SeatAsk::Buy { body, who, .. }, Some(fresh)) if fresh.needed > 0 => SeatAsk::Buy { body, need: fresh, who },
        (ask, _) => ask,
    }
}

/// The send that buys the seats: the panel's body with `addSeats`.
pub(super) fn with_seats(body: &Value) -> Value {
    let mut body = body.clone();
    if let Value::Object(map) = &mut body {
        map.insert("addSeats".into(), json!(true));
    }
    body
}

/// What the page says after a send that bought seats: `Added 2 seats. Invited …`.
pub(super) fn sent_text(text: String, added: u32) -> String {
    if added == 0 {
        text
    } else {
        format!("Added {}. {text}", seats::seats(added))
    }
}

impl MembersPage {
    pub(super) fn render_seat_ask(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let ask = self.seat_ask.as_ref()?;
        let close = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            if self.sending {
                ui::disabled_button(id, label, palette)
            } else {
                ui::ghost_button(id, label, palette).on_click(cx.listener(|this, _, _, cx| {
                    this.seat_ask = None;
                    cx.notify();
                }))
            }
        };
        let (title, text, primary) = match ask {
            SeatAsk::Buy { need, who, .. } => {
                let action = seats::buy_action(need.needed.max(1));
                let primary = if self.sending {
                    ui::disabled_button("members-seats-buy", "Adding…", palette)
                } else {
                    ui::primary_button("members-seats-buy", action, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.buy_seats(window, cx)))
                };
                (
                    Some(seats::buy_title(need.needed.max(1))),
                    seats::buy_body(who, need),
                    Some(primary),
                )
            }
            SeatAsk::Blocked(why) => (None, why.to_string(), None),
            SeatAsk::Card => {
                let navigate = self.ctx.navigate.clone();
                let billing = ui::button("members-seats-billing", "Open Billing", palette)
                    .on_click(move |_, window, cx| navigate(PageId::Billing, window, cx));
                (None, CARD_DECLINED.to_string(), Some(billing))
            }
        };
        let buttons = match (ask, primary) {
            (SeatAsk::Buy { .. }, Some(primary)) => h_flex()
                .justify_end()
                .gap(px(8.))
                .child(close("members-seats-cancel", "Cancel", cx))
                .child(primary),
            (_, primary) => {
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .children(primary)
                    .child(close("members-seats-ok", "OK", cx))
            }
        };
        Some(
            v_flex()
                .gap(px(8.))
                .mb(px(10.))
                .p(px(12.))
                .rounded(px(10.))
                .bg(palette.hover)
                .children(title.map(|title| {
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(title)
                }))
                .child(ui::note(text, palette))
                .child(buttons),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_client::error::core_error;

    fn dry_run(needed: u32, can_buy: bool) -> Value {
        json!({
            "dryRun": true, "toSend": 1,
            "results": [{ "email": "ana@acme.com", "status": "would_invite" }],
            "seats": { "limit": 3, "free": 0, "pending": 0, "available": 0, "needed": needed, "canBuy": can_buy,
                "perSeatUsd": "5", "amountDueUsd": "3.21", "interval": "month" }
        })
    }

    fn body() -> Value {
        json!({ "emails": ["ana@acme.com"], "role": "member", "expect": 1 })
    }

    #[test]
    fn a_dry_run_with_free_seats_sends() {
        assert_eq!(
            after_dry_run(&dry_run(0, true), body(), true, false),
            Next::Send(body())
        );
        assert_eq!(
            after_dry_run(&json!({ "toSend": 1 }), body(), false, false),
            Next::Send(body())
        );
    }

    #[test]
    fn an_owner_is_offered_the_seats_and_an_admin_is_told_to_ask() {
        let Next::Ask(SeatAsk::Buy { body: send, need, who }) = after_dry_run(&dry_run(1, true), body(), true, false)
        else {
            panic!("a buy panel");
        };
        assert_eq!((send, need.needed, who.as_str()), (body(), 1, "ana@acme.com"));
        assert_eq!(
            with_seats(&body()),
            json!({ "emails": ["ana@acme.com"], "role": "member", "expect": 1, "addSeats": true })
        );
        assert_eq!(
            after_dry_run(&dry_run(1, true), body(), false, false),
            Next::Ask(SeatAsk::Blocked(seats::ASK_OWNER))
        );
        assert_eq!(
            after_dry_run(&dry_run(1, false), body(), true, true),
            Next::Ask(SeatAsk::Blocked(seats::CONTACT_US))
        );
        assert_eq!(
            after_dry_run(&dry_run(1, false), body(), true, false),
            Next::Ask(SeatAsk::Blocked(seats::CHECK_BILLING))
        );
    }

    #[test]
    fn a_race_prices_the_panel_from_a_fresh_dry_run() {
        let bare = SeatAsk::Buy {
            body: body(),
            need: InviteSeats {
                needed: 1,
                can_buy: true,
                ..InviteSeats::default()
            },
            who: "ana@acme.com".into(),
        };
        assert_eq!(
            dry_run_of(&with_seats(&body())),
            json!({ "emails": ["ana@acme.com"], "role": "member", "dryRun": true })
        );
        let SeatAsk::Buy { need, .. } = priced(bare.clone(), Some(&dry_run(1, true))) else {
            panic!("a buy panel");
        };
        assert_eq!(need.amount_due_usd.as_deref(), Some("3.21"));
        // The dry run failed: the refusal's numbers, and a prorated amount.
        assert_eq!(priced(bare.clone(), None), bare);
        assert_eq!(
            seats::buy_body(
                "ana@acme.com",
                &InviteSeats {
                    needed: 1,
                    ..InviteSeats::default()
                }
            ),
            "Inviting ana@acme.com needs 1 more seat. You pay a prorated amount today."
        );
        assert_eq!(priced(SeatAsk::Card, Some(&dry_run(1, true))), SeatAsk::Card);
    }

    #[test]
    fn a_refused_send_opens_the_panel_its_code_names() {
        let race = nexus_client::Error::from(core_error(
            409,
            &json!({ "error": { "code": "no_free_seat", "message": "no free seat",
                "nexus": { "needed": 1, "free": 0, "pending": 1, "available": 0, "canBuy": true } } }),
        ));
        let Some(SeatAsk::Buy { body: send, need, who }) = after_refusal(&race, &with_seats(&body()), true, false)
        else {
            panic!("a buy panel");
        };
        assert_eq!((send, need.needed, who.as_str()), (body(), 1, "ana@acme.com"));
        assert_eq!(
            after_refusal(&race, &body(), false, false),
            Some(SeatAsk::Blocked(seats::ASK_OWNER))
        );
        let admin = nexus_client::Error::from(core_error(
            403,
            &json!({ "error": { "code": "seats_need_billing", "message": "billing" } }),
        ));
        assert_eq!(
            after_refusal(&admin, &body(), false, false),
            Some(SeatAsk::Blocked(seats::ASK_OWNER))
        );
        let card = nexus_client::Error::from(core_error(
            402,
            &json!({ "error": { "code": "payment_failed", "message": "declined" } }),
        ));
        assert_eq!(after_refusal(&card, &body(), true, false), Some(SeatAsk::Card));
        let other = nexus_client::Error::from(core_error(409, &json!({ "error": { "code": "count_changed" } })));
        assert_eq!(after_refusal(&other, &body(), true, false), None);
    }

    #[test]
    fn says_the_seats_a_send_bought() {
        assert_eq!(sent_text("Invited ana@acme.com.".into(), 0), "Invited ana@acme.com.");
        assert_eq!(
            sent_text("Invited ana@acme.com.".into(), 1),
            "Added 1 seat. Invited ana@acme.com."
        );
    }
}
