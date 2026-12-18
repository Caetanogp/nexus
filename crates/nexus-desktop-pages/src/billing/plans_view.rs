use super::*;
use nexus_client::billing as wire;
use plans::{CardAction, CatalogPlan, Interval, PlanChoice};

/// The plan cards' state: the interval picked, the priced switch a card shows, and what the last action said.
#[derive(Default)]
pub(super) struct PlanPicker {
    /// `None` follows the plan held now (monthly without one).
    pub(super) interval: Option<Interval>,
    /// A switch's dry run: Confirm sends this same choice.
    pub(super) preview: Option<(PlanChoice, wire::PlanChange)>,
    pub(super) note: Option<Outcome>,
}

impl BillingPage {
    /// The plan cards, outside a free period (its card holds the choice then) and only where plans with cloud hours sell.
    pub(super) fn render_plans(&self, billing: &Billing, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let catalogue = self.catalogue.as_ref().filter(|_| billing.trial.is_none())?;
        let cards = catalogue.cards();
        if cards.is_empty() {
            return None;
        }
        let live = billing.plan.as_ref();
        let interval = self
            .picker
            .interval
            .or(live.map(|live| live.interval))
            .unwrap_or(Interval::Month);
        let saving = catalogue.yearly_saving();
        let chips = catalogue.offers_intervals().then(|| {
            h_flex()
                .gap(px(6.))
                .child(
                    ui::chip(
                        "billing-interval-month",
                        "Monthly",
                        interval == Interval::Month,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_interval(Interval::Month, cx))),
                )
                .child(
                    ui::chip(
                        "billing-interval-year",
                        if saving > 0 {
                            format!("Yearly −{saving}%")
                        } else {
                            "Yearly".into()
                        },
                        interval == Interval::Year,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_interval(Interval::Year, cx))),
                )
        });
        let meta = if catalogue.company {
            "Per seat, for the whole organization"
        } else {
            "For you"
        };
        let enterprise = catalogue.company.then(|| {
            let [name, price, note, action] = plans::ENTERPRISE;
            plan_card(palette)
                .child(card_title(name, false, palette))
                .child(card_price(price, palette))
                .child(ui::note(note, palette))
                .child(div().flex_1())
                .child(ui::note(action, palette))
        });
        Some(
            v_flex()
                .child(
                    h_flex()
                        .justify_between()
                        .child(ui::section_head(
                            if live.is_some() { "Plan" } else { "Choose a plan" },
                            palette,
                        ))
                        .child(
                            h_flex()
                                .mt(px(14.))
                                .gap(px(10.))
                                .child(ui::note(meta, palette))
                                .children(chips),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(10.))
                        .children(
                            cards
                                .into_iter()
                                .map(|plan| self.render_plan_card(plan, interval, billing, palette, cx)),
                        )
                        .children(enterprise),
                )
                .children(outcome(&self.picker.note, palette))
                .child(ui::note(plans::plan_note(live), palette).pt(px(8.))),
        )
    }

    fn render_plan_card(
        &self,
        plan: &CatalogPlan,
        interval: Interval,
        billing: &Billing,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let live = billing.plan.as_ref();
        let price = plans::card_price(plan, interval);
        let billed = price.as_ref().map(|price| price.interval).unwrap_or(interval);
        let choice = PlanChoice::of(plan, billed, live);
        let (yours, action) = plans::card_action(plan, billed, live);
        let name = plans::plan_name(&plan.key);
        let priced = price.as_ref().and_then(|price| plans::price_line(plan, price));
        let working = self.busy == Some(Busy::Plan(plan.key.clone()));
        let locked = self.busy.is_some() || billing.plan_locked;
        // A cancelled plan changes nothing until it is renewed.
        let ending = live.is_some_and(|live| live.ends.is_some());
        let id = |what: &str| SharedString::from(format!("billing-plan-{}-{what}", plan.key));
        let preview = self
            .picker
            .preview
            .as_ref()
            .filter(|(previewed, _)| *previewed == choice)
            .map(|(_, change)| change);
        let actions: AnyElement = match (preview, action) {
            (Some(change), _) => v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(palette.strong)
                        .child(plans::change_preview(change)),
                )
                .child(confirm_row(
                    if working {
                        ui::disabled_button(id("cancel"), "Cancel", palette)
                    } else {
                        ui::ghost_button(id("cancel"), "Cancel", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_plan_preview(cx)))
                    },
                    if locked || ending {
                        ui::disabled_button(id("confirm"), if working { "Changing…" } else { "Confirm" }, palette)
                    } else {
                        ui::primary_button(id("confirm"), "Confirm", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_plan(cx)))
                    },
                ))
                .into_any_element(),
            (None, CardAction::Here) => ui::note("You're on this plan", palette).into_any_element(),
            (None, CardAction::Subscribe) => {
                let button = if locked || priced.is_none() {
                    ui::disabled_button(id("go"), if working { "Opening Stripe…" } else { "Subscribe" }, palette)
                } else {
                    let name = name.clone();
                    ui::button(id("go"), "Subscribe", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.subscribe(choice.clone(), name.clone(), cx)))
                };
                button.into_any_element()
            }
            (None, CardAction::Switch(label)) => {
                let button = if locked || ending || priced.is_none() {
                    ui::disabled_button(id("go"), if working { "Checking…".to_string() } else { label }, palette)
                } else {
                    let name = name.clone();
                    ui::button(id("go"), label, palette).on_click(
                        cx.listener(move |this, _, _, cx| this.preview_plan(choice.clone(), name.clone(), cx)),
                    )
                };
                button.into_any_element()
            }
        };
        plan_card(palette)
            .child(card_title(name, yours, palette))
            .child(match &priced {
                Some(priced) => card_price(priced.clone(), palette),
                None => ui::note("Price unavailable. Try again in a moment.", palette),
            })
            .children(
                price
                    .as_ref()
                    .and_then(plans::price_note)
                    .map(|note| ui::label(note, palette)),
            )
            .children(
                price
                    .as_ref()
                    .map(|price| ui::note(plans::included_line(plan, price), palette)),
            )
            .when(plan.per_seat, |card| {
                card.child(ui::note(plans::card_seats_line(plan, live), palette))
            })
            .child(div().flex_1())
            .child(actions)
    }

    pub(super) fn set_interval(&mut self, interval: Interval, cx: &mut Context<Self>) {
        self.picker.interval = Some(interval);
        self.picker.preview = None;
        cx.notify();
    }

    pub(super) fn cancel_plan_preview(&mut self, cx: &mut Context<Self>) {
        self.picker.preview = None;
        cx.notify();
    }

    /// Stripe Checkout for a plan, in the browser; the page waits for the plan to show.
    pub(super) fn subscribe(&mut self, choice: PlanChoice, name: String, cx: &mut Context<Self>) {
        let Some(billing) = self.billing() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let before = watched_key(WaitKind::Plan, billing);
        self.busy = Some(Busy::Plan(choice.plan.clone()));
        self.picker.note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Post, wire::PLAN.into(), Some(choice.body(None))),
            move |this, answer, cx| {
                this.busy = None;
                match answer.map(|answer| wire::read::<wire::Link>(&answer).url.unwrap_or_default()) {
                    Ok(url) if !url.is_empty() => {
                        crate::external_link::open(&url, cx);
                        this.watch(WaitKind::Plan, before, Deferred::default(), cx);
                    }
                    Ok(_) => this.picker.note = failed("Stripe's page didn't open: Nexus sent no link."),
                    Err(error) => {
                        this.picker.note = failed(&format!(
                            "Stripe's page didn't open for {name}. Nothing changed. {}",
                            plain(&error)
                        ))
                    }
                }
            },
        );
    }

    /// A switch's dry run: what it charges now and when it applies, before anything changes.
    pub(super) fn preview_plan(&mut self, choice: PlanChoice, name: String, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Plan(choice.plan.clone()));
        self.picker.note = None;
        self.picker.preview = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Post, wire::PLAN_CHANGE.into(), Some(choice.body(Some(true)))),
            move |this, answer, _| {
                this.busy = None;
                match answer {
                    Ok(answer) => this.picker.preview = Some((choice, wire::read(&answer))),
                    Err(error) => {
                        this.picker.note = failed(&format!("{name}: the plan didn't change. {}", plain(&error)))
                    }
                }
            },
        );
    }

    /// The previewed switch, for real. A payment the bank must approve opens its page; one Stripe still settles is
    /// waited for.
    pub(super) fn confirm_plan(&mut self, cx: &mut Context<Self>) {
        let Some(billing) = self.billing() else {
            return;
        };
        let Some((choice, previewed)) = self.picker.preview.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let before = watched_key(WaitKind::Plan, billing);
        self.busy = Some(Busy::Plan(choice.plan.clone()));
        self.picker.note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Post, wire::PLAN_CHANGE.into(), Some(choice.body(Some(false)))),
            move |this, answer, cx| {
                this.busy = None;
                let change: wire::PlanChange = match answer {
                    Ok(answer) => wire::read(&answer),
                    Err(error) => {
                        this.picker.note = failed(&format!(
                            "{}: the plan didn't change. {}",
                            plans::plan_name(&choice.plan),
                            plain(&error)
                        ));
                        return;
                    }
                };
                this.picker.preview = None;
                if let Some(url) = change.url.as_deref().filter(|url| !url.is_empty()) {
                    crate::external_link::open(url, cx);
                    this.watch(WaitKind::Plan, before, Deferred::default(), cx);
                    this.top_note = done(
                        "Approve the payment on your bank's page in your browser. The plan shows here once Stripe confirms it.",
                    );
                } else if change.pending {
                    this.watch(WaitKind::Plan, before, Deferred::default(), cx);
                    this.top_note = done("Updating your plan and allowances. This can take a few minutes.");
                } else {
                    this.picker.note = done(plan_changed_note(&choice, &previewed));
                    this.reload(cx);
                }
            },
        );
    }
}

/// What the page says once a switch went through.
pub(super) fn plan_changed_note(choice: &PlanChoice, previewed: &wire::PlanChange) -> String {
    let name = plans::plan_name(&choice.plan);
    if previewed.when.as_deref() == Some("now") {
        format!("You're on {name} now.")
    } else {
        format!(
            "You move to {name} on {}.",
            day_label(previewed.at.as_deref().unwrap_or(""))
        )
    }
}

fn plan_card(palette: Palette) -> Div {
    ui::card(palette).flex_1().min_w(px(200.)).min_h(px(220.))
}

fn card_title(name: impl Into<SharedString>, current: bool, palette: Palette) -> Div {
    h_flex()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(name.into()),
        )
        .when(current, |row| row.child(ui::badge("Current", palette)))
}

fn card_price(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.strong)
        .child(text.into())
}
