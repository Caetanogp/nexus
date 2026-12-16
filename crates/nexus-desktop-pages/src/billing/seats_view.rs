use super::*;
use nexus_client::billing as wire;
use nexus_client::billing::{PlanChange, SeatMember, Seats};
use seats::Bounds;

/// How long the stepper waits after the last press before it asks for the price.
const PREVIEW_DELAY: Duration = Duration::from_millis(250);

/// The Seats section's state: the seats as read, the count the owner steps to, its priced dry run, and the confirm.
pub(super) struct SeatDesk {
    /// `None`: no seat limit here (the seats follow the members), or a Gateway without seats.
    pub(super) seats: Load<Option<Seats>>,
    /// The seat count the stepper shows, when it differs from the plan's.
    pub(super) target: Option<u32>,
    /// The dry run's answer for a count.
    pub(super) preview: Option<(u32, PlanChange)>,
    /// Why the price didn't load.
    pub(super) problem: Option<String>,
    pub(super) confirming: bool,
    pub(super) note: Option<Outcome>,
    pub(super) _price: Option<Task<()>>,
}

impl Default for SeatDesk {
    fn default() -> Self {
        SeatDesk {
            seats: Load::Loading,
            target: None,
            preview: None,
            problem: None,
            confirming: false,
            note: None,
            _price: None,
        }
    }
}

/// What the owner's stepper works with: the seats on the plan now, the range, and a seat's price.
#[derive(Clone)]
pub(super) struct Stepper {
    pub(super) current: u32,
    pub(super) bounds: Bounds,
    pub(super) price: Option<(String, plans::Interval)>,
}

impl BillingPage {
    pub(super) fn read_seats(&mut self, cx: &mut Context<Self>) {
        super::super::read(cx, self.ctx.gateway.query(wire::ORG_SEATS.into()), |this, answer, _| {
            this.seats.seats = match answer {
                Ok(answer) => Load::Ready(Some(wire::read::<Seats>(&answer)).filter(|seats| seats.limit.is_some())),
                Err(error) if billing_off(&error) => Load::Ready(None),
                // A failed refresh keeps what shows.
                Err(_) if matches!(this.seats.seats, Load::Ready(_)) => return,
                Err(error) => Load::Failed(error.into()),
            };
        });
    }

    /// The owner's stepper, when they may buy seats: seats bought on Stripe with the plan held now.
    pub(super) fn stepper(&self, me: &Me, billing: Option<&Billing>) -> Option<Stepper> {
        let Load::Ready(Some(seats)) = &self.seats.seats else {
            return None;
        };
        let live = billing?.plan.as_ref()?;
        if !me.owner || seats.source.as_deref() != Some("stripe") {
            return None;
        }
        let min_seats = self
            .catalogue
            .as_ref()
            .and_then(|catalogue| catalogue.find(&live.plan))
            .map(|plan| plan.min_seats)
            .unwrap_or(1);
        let current = seats.limit.unwrap_or(live.seats);
        Some(Stepper {
            current,
            bounds: seats::bounds(seats.assigned, min_seats, current, seats::Cap::of(seats)),
            price: seats::seat_price(Some(live), self.catalogue.as_ref()),
        })
    }

    pub(super) fn render_seats(
        &self,
        me: &Me,
        billing: Option<&Billing>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let seats = match &self.seats.seats {
            Load::Ready(Some(seats)) => seats,
            Load::Ready(None) | Load::Loading => return None,
            Load::Failed(error) => {
                return Some(
                    v_flex()
                        .child(ui::section_head("Seats", palette))
                        .child(ui::error_line(format!("Seats didn't load: {error}"), palette))
                        .child(
                            ui::button("billing-seats-retry", words::TRY_AGAIN, palette)
                                .mt(px(8.))
                                .on_click(cx.listener(|this, _, _, cx| this.read_seats(cx))),
                        ),
                );
            }
        };
        let live = billing.and_then(|billing| billing.plan.as_ref());
        let stepper = self.stepper(me, billing);
        let price = seats::seat_price(live, self.catalogue.as_ref());
        let limit = seats.limit.unwrap_or(seats.assigned);
        let (used, free) = seats::summary(seats);
        let pending = live
            .and_then(|live| live.pending.as_ref().filter(|pending| pending.seats != live.seats))
            .map(|pending| {
                format!(
                    "Drops to {} on {}",
                    seats::plural(pending.seats),
                    short_day(&pending.at)
                )
            });
        let head = h_flex()
            .flex_wrap()
            .justify_between()
            .gap(px(12.))
            .child(
                v_flex()
                    .gap(px(6.))
                    .min_w(px(200.))
                    .child(div().text_size(px(14.)).text_color(palette.strong).child(match &free {
                        Some(free) => format!("{used} · {free}"),
                        None => used,
                    }))
                    .child(meter(seats.assigned.min(limit), limit, palette)),
            )
            .children(live.map(|live| {
                v_flex()
                    .items_end()
                    .child(ui::note(
                        seats::plan_seat_line(&live.plan, price.as_ref(), limit),
                        palette,
                    ))
                    .children(pending.map(|pending| ui::label(pending, palette)))
            }));
        let grant = stepper.is_none() && me.assigns_seats && seats.source.as_deref() == Some("grant");
        Some(
            v_flex()
                .child(ui::section_head("Seats", palette))
                .child(
                    ui::card(palette)
                        .gap(px(12.))
                        .child(head)
                        .children(stepper.map(|stepper| self.render_stepper(stepper, palette, cx))),
                )
                .when(grant, |column| {
                    column.child(
                        ui::note(
                            "Nexus sets your number of seats. Ask your Nexus contact to change it.",
                            palette,
                        )
                        .pt(px(8.)),
                    )
                })
                .children(outcome(&self.seats.note, palette))
                .child(if me.assigns_seats {
                    self.render_seat_list(seats, me, palette, cx).into_any_element()
                } else {
                    let holds = seats
                        .members
                        .iter()
                        .any(|member| member.user_id == me.user_id && member.holds_seat);
                    ui::note(seats::self_text(holds), palette).pt(px(8.)).into_any_element()
                }),
        )
    }

    fn render_stepper(&self, stepper: Stepper, palette: Palette, cx: &mut Context<Self>) -> Div {
        let Stepper { current, bounds, price } = stepper.clone();
        let target = self.seats.target.unwrap_or(current);
        let changed = target != current;
        let priced = self
            .seats
            .preview
            .as_ref()
            .filter(|(at, _)| *at == target)
            .map(|(_, change)| change);
        let text = seats::preview(current, target, price.as_ref(), priced);
        let text = if text.is_empty() {
            price
                .as_ref()
                .map(|(amount, interval)| {
                    format!(
                        "{} a {} for {}.",
                        seats::seats_cost(amount, current),
                        interval.word(),
                        seats::plural(current)
                    )
                })
                .unwrap_or_default()
        } else if priced.is_none() && self.seats.problem.is_none() {
            format!("{text} Checking the price…")
        } else {
            text
        };
        let busy = self.busy.is_some();
        let step = |id: &'static str, label: &'static str, next: u32, enabled: bool, cx: &mut Context<Self>| {
            if enabled && !busy {
                let stepper = stepper.clone();
                ui::button(id, label, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.step_seats(i64::from(next), &stepper, cx)))
            } else {
                ui::disabled_button(id, label, palette)
            }
        };
        let minus = step(
            "billing-seats-fewer",
            "−",
            target.saturating_sub(1),
            target > bounds.min,
            cx,
        );
        let plus = step("billing-seats-more", "+", target + 1, target < bounds.max, cx);
        v_flex()
            .gap(px(8.))
            .pt(px(4.))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.strong)
                            .child("Seats on the plan"),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(minus)
                            .child(
                                div()
                                    .min_w(px(36.))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.strong)
                                    .child(target.to_string()),
                            )
                            .child(plus),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(2.))
                            .child(ui::note(text, palette))
                            .children(bounds.why(target).map(|why| ui::label(why, palette)))
                            .children(bounds.why_not_more(target).map(|why| ui::label(why, palette))),
                    )
                    .when(changed && !self.seats.confirming, |row| {
                        row.child(
                            ui::ghost_button("billing-seats-cancel", "Cancel", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_seats(cx))),
                        )
                        .child(if priced.is_some() && !busy {
                            ui::primary_button("billing-seats-review", "Review", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.review_seats(cx)))
                        } else {
                            ui::disabled_button("billing-seats-review", "Review", palette)
                        })
                    }),
            )
            .children(
                self.seats
                    .problem
                    .clone()
                    .map(|problem| ui::error_line(problem, palette)),
            )
            .children(
                priced
                    .filter(|_| self.seats.confirming && changed)
                    .map(|change| self.render_seat_confirm(current, target, price.as_ref(), change, palette, cx)),
            )
    }

    fn render_seat_confirm(
        &self,
        current: u32,
        target: u32,
        price: Option<&(String, plans::Interval)>,
        change: &PlanChange,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let adding = target > current;
        let verb = seats::verb(current, target);
        let mut rows = vec![("Seats", format!("{current} → {target}"))];
        if let Some((amount, interval)) = price {
            rows.push((
                if *interval == plans::Interval::Year {
                    "Each year"
                } else {
                    "Each month"
                },
                seats::seats_cost(amount, target),
            ));
        }
        rows.push(if adding {
            (
                "Today",
                seats::due(change).unwrap_or_else(|| "A prorated charge".into()),
            )
        } else {
            ("From", day_label(change.at.as_deref().unwrap_or("")))
        });
        let working = self.busy == Some(Busy::Seats);
        v_flex()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(palette.hover)
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child(format!("{verb}?")),
            )
            .child(ui::note(seats::preview(current, target, price, Some(change)), palette))
            .child(facts(rows, palette))
            .child(ui::label(
                if adding {
                    "The new seats are free to give out at once."
                } else {
                    "Members keep their seats. Take seats back before the date if more are given out."
                },
                palette,
            ))
            .child(confirm_row(
                if working {
                    ui::disabled_button("billing-seats-confirm-cancel", "Cancel", palette)
                } else {
                    ui::ghost_button("billing-seats-confirm-cancel", "Cancel", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.close_seat_confirm(cx)))
                },
                if self.busy.is_some() {
                    ui::disabled_button(
                        "billing-seats-apply",
                        if working {
                            if adding {
                                "Adding…".to_string()
                            } else {
                                "Removing…".to_string()
                            }
                        } else {
                            verb
                        },
                        palette,
                    )
                } else {
                    ui::primary_button("billing-seats-apply", verb, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.apply_seats(cx)))
                },
            ))
    }

    fn render_seat_list(&self, seats: &Seats, me: &Me, palette: Palette, cx: &mut Context<Self>) -> Div {
        let can_buy = self.stepper(me, self.billing()).is_some();
        let full = seats::full(seats);
        v_flex()
            .pt(px(8.))
            .children(seats::order(&seats.members).into_iter().map(|member| {
                let working = self.busy == Some(Busy::Seat(member.user_id.clone()));
                let label = seats::seat_action(working, member.holds_seat, full && can_buy);
                let id = SharedString::from(format!("billing-seat-{}", member.user_id));
                let detail = if member.user_id == me.user_id {
                    format!("{} · you", member.email)
                } else {
                    member.email.clone()
                };
                let action = if self.busy.is_some() {
                    ui::disabled_button(id, label, palette)
                } else if member.holds_seat {
                    let member = member.clone();
                    ui::ghost_button(id, label, palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_seat(&member, can_buy, cx)))
                } else {
                    let member = member.clone();
                    ui::button(id, label, palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_seat(&member, can_buy, cx)))
                };
                ui::row(palette)
                    .child(ui::two_lines(seats::who(&member).to_string(), detail, palette).flex_1())
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(if member.holds_seat {
                                palette.muted
                            } else {
                                palette.faint
                            })
                            .child(if member.holds_seat {
                                "Has a seat"
                            } else {
                                "No seat · no plan allowance"
                            }),
                    )
                    .child(action)
            }))
    }

    // -------------------------------------------------------------- Changes

    /// The stepper moved: the count stays in range, and its price is asked for once the presses stop.
    pub(super) fn step_seats(&mut self, value: i64, stepper: &Stepper, cx: &mut Context<Self>) {
        let next = stepper.bounds.clamp(value);
        self.seats.target = (next != stepper.current).then_some(next);
        self.seats.preview = None;
        self.seats.problem = None;
        self.seats.confirming = false;
        self.seats.note = None;
        self.seats._price = None;
        if next != stepper.current {
            let gateway = self.ctx.gateway.clone();
            self.seats._price = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PREVIEW_DELAY).await;
                let body = json!({ "seats": next, "dryRun": true });
                let answer = gateway.request_typed(Verb::Post, wire::SEATS.into(), Some(body)).await;
                this.update(cx, |this, cx| {
                    if this.seats.target != Some(next) {
                        return;
                    }
                    match answer {
                        Ok(answer) => this.seats.preview = Some((next, wire::read(&answer))),
                        Err(error) => {
                            this.seats.problem = Some(seats::refusal(&error, "The price didn't load. Nothing changed."))
                        }
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    pub(super) fn cancel_seats(&mut self, cx: &mut Context<Self>) {
        self.seats.target = None;
        self.seats.preview = None;
        self.seats.problem = None;
        self.seats.confirming = false;
        self.seats._price = None;
        cx.notify();
    }

    pub(super) fn review_seats(&mut self, cx: &mut Context<Self>) {
        self.seats.confirming = true;
        cx.notify();
    }

    pub(super) fn close_seat_confirm(&mut self, cx: &mut Context<Self>) {
        self.seats.confirming = false;
        cx.notify();
    }

    /// The confirmed seat count: more seats now, paid prorated; fewer at the period's end.
    pub(super) fn apply_seats(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.seats.target else {
            return;
        };
        if self.busy.is_some() || !self.seats.confirming {
            return;
        }
        self.busy = Some(Busy::Seats);
        self.seats.note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx.gateway.request_typed(
                Verb::Post,
                wire::SEATS.into(),
                Some(json!({ "seats": target, "dryRun": false })),
            ),
            move |this, answer, cx| {
                this.busy = None;
                match answer {
                    Ok(answer) => {
                        let change: PlanChange = wire::read(&answer);
                        this.seats.note = done(seats::changed_note(target, &change));
                        this.seats.target = None;
                        this.seats.preview = None;
                        this.seats.confirming = false;
                        this.reload(cx);
                    }
                    Err(error) => {
                        this.seats.note =
                            failed(&seats::refusal(&error, "The seats didn't change. Nothing was charged."))
                    }
                }
            },
        );
    }

    /// Give or take back a member's seat. Giving with none free steps the owner's count up one, or tells an admin
    /// to ask an owner.
    pub(super) fn toggle_seat(&mut self, member: &SeatMember, can_buy: bool, cx: &mut Context<Self>) {
        let Load::Ready(Some(seats)) = &self.seats.seats else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        if !member.holds_seat && seats::full(seats) {
            self.need_seat(can_buy, cx);
            return;
        }
        let holds = member.holds_seat;
        let who = seats::who(member).to_string();
        let path = wire::org_seat(&member.user_id);
        self.busy = Some(Busy::Seat(member.user_id.clone()));
        self.seats.note = None;
        cx.notify();
        let request = if holds {
            self.ctx.gateway.request_typed(Verb::Delete, path, None)
        } else {
            self.ctx.gateway.request_typed(Verb::Put, path, Some(json!({})))
        };
        fetch(cx, request, move |this, answer, cx| {
            this.busy = None;
            match answer {
                Ok(_) => this.read_seats(cx),
                Err(error) if seats::no_free_seat(&error) => this.need_seat(can_buy, cx),
                Err(error) => {
                    this.seats.note = failed(&format!(
                        "{who}: the seat didn't change. {}",
                        seats::refusal(&error, "")
                    ))
                }
            }
        });
    }

    /// No seat is free: the owner gets the stepper one seat up; anyone else is told to ask an owner.
    fn need_seat(&mut self, can_buy: bool, cx: &mut Context<Self>) {
        let Some(stepper) = self
            .me_ready()
            .and_then(|me| self.stepper(&me, self.billing()))
            .filter(|_| can_buy)
        else {
            self.seats.note = done("No seat is free. Ask an owner to add seats.");
            cx.notify();
            return;
        };
        let up = self.seats.target.unwrap_or(stepper.current).max(stepper.current + 1);
        self.step_seats(i64::from(up), &stepper, cx);
    }

    pub(super) fn me_ready(&self) -> Option<Me> {
        match &self.me {
            Load::Ready(me) => Some(me.clone()),
            _ => None,
        }
    }
}

/// Seats in use of the limit: one cell per seat for a small team, one bar for a large one.
fn meter(used: u32, limit: u32, palette: Palette) -> Div {
    let fill = palette.muted;
    if limit <= seats::CELLS_UP_TO {
        h_flex().gap(px(2.)).w(px(240.)).children((0..limit).map(|index| {
            div()
                .flex_1()
                .h(px(6.))
                .rounded(px(2.))
                .bg(if index < used { fill } else { palette.hover })
        }))
    } else {
        h_flex().w(px(240.)).h(px(6.)).rounded(px(3.)).bg(palette.hover).child(
            div()
                .h_full()
                .w(relative(used as f32 / limit.max(1) as f32))
                .rounded(px(3.))
                .bg(fill),
        )
    }
}
