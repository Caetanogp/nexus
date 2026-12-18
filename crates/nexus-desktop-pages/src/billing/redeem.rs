//! "Have a code?" (the web app's code box on Billing): an owner types a promo or partner code, and Gateway's
//! `POST /v1/partner-codes/redeem` says what it gave. A promo code applies to this organization. A partner code makes
//! or joins its own company. A code that works shows what it gave, and the page reads billing again, so the new credit
//! or plan shows at once.

use super::*;
use nexus_client::codes::{self, Promo, Redemption};
use plans::plan_name;

/// The text field's placeholder, and the name a screen reader reads.
pub(super) const PLACEHOLDER: &str = "Promo or partner code";
const CREDIT_NOTE: &str = "Credit pays for use before the card does.";

/// What a code gave: a title, one large figure, the line under it, the facts and a note.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Gift {
    pub(super) title: &'static str,
    pub(super) figure: Option<String>,
    pub(super) lead: String,
    pub(super) facts: Vec<(&'static str, String)>,
    pub(super) note: Option<String>,
}

fn months(count: Option<u32>) -> Option<String> {
    match count {
        Some(1) => Some("1 month".into()),
        Some(count) if count > 0 => Some(format!("{count} months")),
        _ => None,
    }
}

fn added(amount: Option<&str>) -> String {
    format!("+{}", money(amount.unwrap_or("0")))
}

/// What a promo code gave, by its kind. `None` for a kind this app does not know.
fn promo_gift(
    promo: &Promo,
    org: &str,
) -> Option<(Option<String>, String, Vec<(&'static str, String)>, Option<String>)> {
    let ends = promo.ends_at.as_deref().map(day_label);
    let mut facts = Vec::new();
    let mut fact = |label: &'static str, value: Option<String>| {
        if let Some(value) = value {
            facts.push((label, value));
        }
    };
    let (figure, lead, note) = match promo.kind.as_deref()? {
        "credit" => (
            added(promo.credit_usd.as_deref()),
            format!("of credit, added to {org}"),
            Some(CREDIT_NOTE.to_string()),
        ),
        "monthly_credit" => {
            fact("For", months(promo.months));
            fact("Until", ends);
            (
                added(promo.monthly_credit_usd.as_deref()),
                format!("of credit for {org}, each month"),
                Some(format!("This month's credit is already added. {CREDIT_NOTE}")),
            )
        }
        "plan_time" => {
            let plan = promo
                .plan
                .as_deref()
                .map(plan_name)
                .unwrap_or_else(|| "Plan time".into());
            let lead = match ends {
                Some(ends) => format!("free for {org} until {ends}"),
                None => format!("free for {org}"),
            };
            (plan, lead, None)
        }
        "model_discount" => {
            fact("Up to", promo.cap_usd.as_deref().map(money));
            let model = promo.model.as_deref().unwrap_or("that model");
            (
                format!("{}%", promo.percent.unwrap_or(0)),
                format!("of the spend on {model} comes back as credit"),
                None,
            )
        }
        "team_discount" => {
            fact("Up to", promo.max_percent.map(|max| format!("{max}%")));
            fact("For", months(promo.months));
            (
                format!("{}%", promo.percent_per_teammate.unwrap_or(0)),
                "off the plan for each teammate who joins".into(),
                None,
            )
        }
        "cloud_hours" => {
            let hours = promo.hours.unwrap_or(0);
            (
                format!("{hours} {}", if hours == 1 { "hour" } else { "hours" }),
                format!("of cloud time, free for {org}"),
                None,
            )
        }
        "cloud_discount" => {
            fact("Up to", promo.cap_usd.as_deref().map(money));
            (
                format!("{}%", promo.percent.unwrap_or(0)),
                format!("off cloud use for {org}"),
                None,
            )
        }
        _ => return None,
    };
    Some((Some(figure), lead, facts, note))
}

/// What a redeemed `code` gave `org`, for the card that shows after it works.
pub(super) fn gift(done: &Redemption, code: &str, org: &str) -> Gift {
    let mut facts = vec![("Code", code.trim().to_string())];
    if let Some(promo) = &done.promo {
        if let Some(label) = promo.label.as_deref().filter(|label| !label.is_empty()) {
            facts.push(("Offer", label.to_string()));
        }
        let (figure, lead, more, note) = promo_gift(promo, org)
            .unwrap_or_else(|| (None, format!("The code is applied to {org}."), Vec::new(), None));
        facts.extend(more);
        return Gift {
            title: "Code applied",
            figure,
            lead,
            facts,
            note,
        };
    }
    if let Some(company) = &done.org {
        let lead = if done.created {
            "is ready, and you own it"
        } else {
            "now includes you"
        };
        return Gift {
            title: if done.created {
                "Company created"
            } else {
                "Company joined"
            },
            figure: Some(company.name.clone()),
            lead: lead.into(),
            facts,
            note: None,
        };
    }
    Gift {
        title: "Code applied",
        figure: None,
        lead: "The code is redeemed.".into(),
        facts,
        note: None,
    }
}

/// The line under the box: where a code applies.
pub(super) fn where_it_applies(org: &str) -> String {
    format!("A promo code applies to {org}. A partner code makes or joins its own company.")
}

impl BillingPage {
    /// Send the typed code. A code that works shows what it gave and reads billing again; one that does not says why.
    pub(super) fn redeem(&mut self, cx: &mut Context<Self>) {
        let typed = self.code.read(cx).value().trim().to_string();
        if typed.is_empty() || self.busy.is_some() {
            return;
        }
        let org = match &self.me {
            Load::Ready(me) if !me.name.is_empty() => me.name.clone(),
            _ => "this organization".to_string(),
        };
        self.busy = Some(Busy::Redeem);
        self.redeem_note = None;
        self.redeemed = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Post, codes::REDEEM.into(), Some(codes::redeem_body(&typed))),
            move |this, answer, cx| {
                this.busy = None;
                match answer {
                    Ok(answer) => {
                        this.redeemed = Some(gift(&codes::read(&answer), &typed, &org));
                        // The credit, plan or seats the code gave.
                        this.reload(cx);
                    }
                    Err(error) => this.redeem_note = failed(&format!("That code didn't work. {}", plain(&error))),
                }
            },
        );
    }

    /// Close what the code gave, and empty the box for the next code.
    fn close_redeemed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.redeemed = None;
        self.code.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    pub(super) fn render_redeem(&self, org: &str, palette: Palette, cx: &mut Context<Self>) -> Div {
        let head = v_flex()
            .child(ui::section_head("Have a code?", palette))
            .child(ui::note(where_it_applies(org), palette).pb(px(8.)));
        if let Some(gift) = &self.redeemed {
            return head.child(
                render_gift(gift, palette).child(
                    h_flex().justify_end().child(
                        ui::primary_button("billing-redeem-done", "Done", palette)
                            .on_click(cx.listener(|this, _, window, cx| this.close_redeemed(window, cx))),
                    ),
                ),
            );
        }
        let busy = self.busy == Some(Busy::Redeem);
        let locked = self.busy.is_some();
        let empty = self.code.read(cx).value().trim().is_empty();
        let action = if busy {
            ui::disabled_button("billing-redeem", "Redeeming…", palette)
        } else if locked || empty {
            ui::disabled_button("billing-redeem", "Redeem", palette)
        } else {
            ui::button("billing-redeem", "Redeem", palette).on_click(cx.listener(|this, _, _, cx| this.redeem(cx)))
        };
        head.child(
            h_flex()
                .gap(px(8.))
                .child(field(&self.code, 280., busy, palette))
                .child(action),
        )
        .children(outcome(&self.redeem_note, palette))
    }
}

/// The card after a code works: the figure in the large type the page uses for money, the line under it and the facts.
fn render_gift(gift: &Gift, palette: Palette) -> Div {
    ui::card(palette)
        .gap(px(10.))
        .child(ui::label(gift.title, palette))
        .child(
            v_flex()
                .gap(px(2.))
                .children(gift.figure.clone().map(|figure| {
                    div()
                        .text_size(px(28.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(figure)
                }))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(gift.lead.clone()),
                ),
        )
        .child(facts(gift.facts.clone(), palette))
        .children(gift.note.clone().map(|note| ui::note(note, palette)))
}

#[cfg(test)]
mod tests {
    use super::*;
    // The glob import of gpui_kit brings its own `test` macro: name the built-in one.
    use core::prelude::v1::test;

    fn redeemed(answer: Value) -> Gift {
        gift(&codes::read(&answer), " SPRING20 ", "Acme")
    }

    #[test]
    fn a_credit_code_shows_the_amount_added_to_the_organization() {
        let gift = redeemed(json!({ "promo": { "label": "spring", "kind": "credit", "creditUsd": "20.000000" } }));
        assert_eq!(gift.title, "Code applied");
        assert_eq!(gift.figure.as_deref(), Some("+$20"));
        assert_eq!(gift.lead, "of credit, added to Acme");
        assert_eq!(
            gift.facts,
            vec![("Code", "SPRING20".into()), ("Offer", "spring".into())]
        );
        assert_eq!(gift.note.as_deref(), Some(CREDIT_NOTE));
    }

    #[test]
    fn a_monthly_credit_says_how_long_it_lasts() {
        let gift = redeemed(json!({ "promo": {
            "kind": "monthly_credit", "monthlyCreditUsd": 25, "months": 12, "endsAt": "2027-11-30T00:00:00Z"
        } }));
        assert_eq!(gift.figure.as_deref(), Some("+$25"));
        assert_eq!(gift.lead, "of credit for Acme, each month");
        assert!(gift.facts.contains(&("For", "12 months".into())));
        assert!(gift.facts.contains(&("Until", "30 Nov 2027".into())));
    }

    #[test]
    fn plan_time_and_discounts_name_what_they_give() {
        let plan = redeemed(
            json!({ "promo": { "kind": "plan_time", "plan": "teams_plus", "endsAt": "2027-01-31T00:00:00Z" } }),
        );
        assert_eq!(plan.figure.as_deref(), Some("Teams Plus"));
        assert_eq!(plan.lead, "free for Acme until 31 Jan 2027");
        let model = redeemed(
            json!({ "promo": { "kind": "model_discount", "model": "claude-opus", "percent": 20, "capUsd": "50" } }),
        );
        assert_eq!(model.figure.as_deref(), Some("20%"));
        assert!(model.facts.contains(&("Up to", "$50".into())));
        let team = redeemed(
            json!({ "promo": { "kind": "team_discount", "percentPerTeammate": 10, "maxPercent": 50, "months": 1 } }),
        );
        assert_eq!(team.figure.as_deref(), Some("10%"));
        assert!(team.facts.contains(&("For", "1 month".into())));
        let hours = redeemed(json!({ "promo": { "kind": "cloud_hours", "hours": 5, "percent": 100, "capUsd": "5" } }));
        assert_eq!(hours.figure.as_deref(), Some("5 hours"));
        let cloud = redeemed(json!({ "promo": { "kind": "cloud_discount", "percent": 30, "capUsd": "100" } }));
        assert_eq!(
            (cloud.figure.as_deref(), cloud.lead.as_str()),
            (Some("30%"), "off cloud use for Acme")
        );
    }

    #[test]
    fn a_partner_code_names_the_company_it_made_or_joined() {
        let made = redeemed(json!({ "org": { "id": "ten_1", "name": "Globex" }, "created": true, "seat": true }));
        assert_eq!(
            (made.title, made.figure.as_deref()),
            ("Company created", Some("Globex"))
        );
        let joined = redeemed(json!({ "org": { "id": "ten_1", "name": "Globex" }, "joined": true }));
        assert_eq!(
            (joined.title, joined.lead.as_str()),
            ("Company joined", "now includes you")
        );
    }

    #[test]
    fn a_kind_this_app_does_not_know_still_says_the_code_applied() {
        let gift = redeemed(json!({ "promo": { "kind": "free_lunch" } }));
        assert_eq!((gift.title, gift.figure.as_deref()), ("Code applied", None));
        assert_eq!(gift.lead, "The code is applied to Acme.");
        assert_eq!(redeemed(json!({})).lead, "The code is redeemed.");
    }
}
