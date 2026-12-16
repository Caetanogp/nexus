use super::*;
use free_period::{ChoiceCard, Stage, Tone};
use nexus_client::billing as wire;

/// The free period's choice: whether an owner reopened it, the paid choice being confirmed, and what it said.
#[derive(Default)]
pub(super) struct TrialDesk {
    pub(super) changing: bool,
    /// The choice whose confirm is open.
    pub(super) confirming: Option<String>,
    pub(super) note: Option<Outcome>,
}

impl BillingPage {
    /// The free period's card while it runs. `read_only`: a member sees the card, without the choice or the card setup.
    pub(super) fn render_free_period(
        &self,
        billing: &Billing,
        read_only: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let now = now_ms();
        let trial = billing.trial.as_ref().filter(|trial| trial.running(now))?;
        let head = free_period::head(trial, now);
        let meters = free_period::meters(billing.allowance.as_ref());
        let (tone, lead) = free_period::tone(trial, &meters);
        let stage = free_period::stage(trial, now);
        let chosen = match &stage {
            Stage::Chosen(choice) => Some(choice.clone()),
            _ => None,
        };
        let desk = &self.trial_desk;
        let picking = !read_only && (stage == Stage::Choose || (chosen.is_some() && desk.changing));
        let in_use = match &self.seats.seats {
            Load::Ready(Some(seats)) => Some(seats.members.len() as u32),
            _ => None,
        };
        let busy = self.busy.is_some();
        let bar = |share: f32, warn: bool| {
            h_flex().w_full().h(px(6.)).rounded(px(3.)).bg(palette.hover).child(
                div()
                    .h_full()
                    .w(relative(share.clamp(0., 1.)))
                    .rounded(px(3.))
                    .bg(if warn { palette.warning } else { palette.muted }),
            )
        };
        let foot = if read_only {
            h_flex().child(ui::note(free_period::MEMBER_LINE, palette))
        } else if trial.has_card {
            h_flex().child(ui::note(free_period::CARD_LINE, palette))
        } else {
            let stripe = self.busy == Some(Busy::Stripe);
            h_flex()
                .gap(px(10.))
                .child(ui::note(free_period::NO_CARD_LINE, palette).flex_1())
                .child(if busy {
                    ui::disabled_button(
                        "billing-trial-card",
                        if stripe {
                            "Opening Stripe…"
                        } else {
                            free_period::ADD_CARD
                        },
                        palette,
                    )
                } else if picking {
                    // While the plan cards show, choosing a plan is the one primary action.
                    ui::button("billing-trial-card", free_period::ADD_CARD, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.card_setup(Deferred::default(), cx)))
                } else {
                    ui::primary_button("billing-trial-card", free_period::ADD_CARD, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.card_setup(Deferred::default(), cx)))
                })
        };
        let card = ui::card(palette)
            .gap(px(10.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .when(tone != Tone::Calm, |row| {
                        row.child(div().size(px(7.)).flex_none().rounded(px(3.5)).bg(palette.warning))
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(head.title),
                    )
                    .child(div().text_size(px(13.)).text_color(palette.muted).child(head.left)),
            )
            .child(
                v_flex().gap(px(4.)).child(bar(head.elapsed, false)).child(
                    h_flex()
                        .justify_between()
                        .child(ui::label(head.from, palette))
                        .child(ui::label(head.to, palette)),
                ),
            )
            .children(lead.map(|lead| div().text_size(px(13.)).text_color(palette.foreground).child(lead)))
            .children(meters.iter().map(|meter| {
                // Amber from 80% while no card is on file.
                let warn = !trial.has_card && meter.share >= 0.8;
                h_flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(96.))
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(palette.strong)
                            .child(meter.label),
                    )
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .child(meter.text.clone()),
                    )
                    .child(div().flex_1().child(bar(meter.share as f32, warn)))
            }))
            .child(ui::note(free_period::seats_line(trial.seats, in_use), palette))
            .children(chosen.as_ref().map(|choice| {
                h_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.strong)
                            .child(free_period::chosen_line(trial, choice, self.catalogue.as_ref())),
                    )
                    .when(!read_only && !desk.changing, |row| {
                        row.child(
                            ui::ghost_button("billing-trial-change", "Change", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.reopen_trial_choice(true, cx))),
                        )
                    })
            }))
            .child(foot);
        let cards = picking.then(|| {
            let choices = free_period::choice_cards(trial, self.catalogue.as_ref());
            v_flex()
                .child(
                    h_flex()
                        .justify_between()
                        .child(ui::section_head("Choose your plan", palette))
                        .child(if chosen.is_some() {
                            ui::ghost_button("billing-trial-keep", "Keep my choice", palette)
                                .mt(px(14.))
                                .on_click(cx.listener(|this, _, _, cx| this.reopen_trial_choice(false, cx)))
                                .into_any_element()
                        } else {
                            ui::note(free_period::no_choice_line(trial), palette)
                                .mt(px(14.))
                                .into_any_element()
                        }),
                )
                .child(
                    h_flex().flex_wrap().items_start().gap(px(10.)).children(
                        choices
                            .into_iter()
                            .map(|card| self.render_choice_card(card, chosen.as_deref(), trial.has_card, palette, cx)),
                    ),
                )
        });
        Some(
            v_flex()
                .gap(px(4.))
                .mb(px(12.))
                .child(card)
                .children(cards)
                .children(outcome(&desk.note, palette)),
        )
    }

    fn render_choice_card(
        &self,
        card: ChoiceCard,
        chosen: Option<&str>,
        has_card: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = |what: &str| SharedString::from(format!("billing-trial-{}-{what}", card.choice));
        let saving = self.busy == Some(Busy::Trial(card.choice.clone()));
        let confirming = self.trial_desk.confirming.as_deref() == Some(card.choice.as_str());
        let picked = chosen == Some(card.choice.as_str());
        let action: Stateful<Div> = if self.busy.is_some() || picked {
            ui::disabled_button(
                id("go"),
                if saving {
                    "Saving…".to_string()
                } else {
                    card.action.clone()
                },
                palette,
            )
        } else {
            let choice = card.choice.clone();
            let confirm_first = card.summary.is_some();
            let button = if card.current {
                ui::primary_button(id("go"), card.action.clone(), palette)
            } else {
                ui::button(id("go"), card.action.clone(), palette)
            };
            button.on_click(cx.listener(move |this, _, _, cx| {
                if confirm_first {
                    this.trial_desk.confirming = Some(choice.clone());
                    cx.notify();
                } else {
                    this.choose_trial_plan(choice.clone(), cx);
                }
            }))
        };
        let confirm = confirming.then(|| {
            let choice = card.choice.clone();
            v_flex()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(10.))
                .bg(palette.hover)
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(format!("{}?", card.action)),
                )
                .child(ui::note(card.summary.clone().unwrap_or_default(), palette))
                .child(confirm_row(
                    ui::ghost_button(id("cancel"), "Cancel", palette).on_click(cx.listener(|this, _, _, cx| {
                        this.trial_desk.confirming = None;
                        cx.notify();
                    })),
                    if self.busy.is_some() {
                        ui::disabled_button(id("confirm"), if saving { "Saving…" } else { "Confirm" }, palette)
                    } else {
                        ui::primary_button(
                            id("confirm"),
                            if has_card { "Confirm" } else { "Add card and confirm" },
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_trial_plan(choice.clone(), cx)))
                    },
                ))
        });
        ui::card(palette)
            .flex_1()
            .min_w(px(200.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(card.name.clone()),
                    )
                    .when(card.current, |row| row.child(ui::badge("Current plan", palette)))
                    .when(picked, |row| row.child(ui::badge("Chosen", palette))),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child(card.price.clone()),
            )
            .children(card.from.clone().map(|from| ui::label(from, palette)))
            .child(ui::note(card.includes.clone(), palette))
            .child(div().pt(px(4.)).child(action))
            .children(confirm)
    }

    pub(super) fn reopen_trial_choice(&mut self, changing: bool, cx: &mut Context<Self>) {
        self.trial_desk.changing = changing;
        self.trial_desk.confirming = None;
        cx.notify();
    }

    /// Save the plan for after the free period. Nothing is charged before it ends; a paid choice with no card goes on
    /// to Stripe's card page.
    pub(super) fn choose_trial_plan(&mut self, choice: String, cx: &mut Context<Self>) {
        let Some(billing) = self.billing() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let has_card = billing.trial.as_ref().is_some_and(|trial| trial.has_card);
        let before = watched_key(WaitKind::Card, billing);
        self.busy = Some(Busy::Trial(choice.clone()));
        self.trial_desk.note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Post, wire::TRIAL_CHOICE.into(), Some(json!({ "plan": choice }))),
            move |this, answer, cx| {
                this.busy = None;
                let answer: wire::TrialChoice = match answer {
                    Ok(answer) => wire::read(&answer),
                    Err(error) => {
                        this.trial_desk.note =
                            failed(&format!("Your choice didn't save. Nothing changed. {}", plain(&error)));
                        return;
                    }
                };
                this.trial_desk.confirming = None;
                this.trial_desk.changing = false;
                this.reload(cx);
                if choice == "free" {
                    return;
                }
                match answer.checkout.and_then(|link| link.url).filter(|url| !url.is_empty()) {
                    Some(url) => {
                        crate::external_link::open(&url, cx);
                        this.watch(WaitKind::Card, before, Deferred::default(), cx);
                    }
                    None if !has_card => this.card_setup(Deferred::default(), cx),
                    None => {}
                }
            },
        );
    }
}
