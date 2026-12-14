//! The payment methods: the primary, which every charge goes to first, and at most one additional (the backup card).
//! An auto top-up or a usage charge the primary declines is tried once on the additional; never a credit purchase,
//! never a charge the bank wants confirmed. A backup is offered only once a primary is on file, and only by a
//! Gateway that reports one.

use super::*;
use nexus_client::billing as wire;

/// Under the payment methods: when Nexus uses the additional one.
pub(super) const ADDITIONAL_NOTE: &str = "If your primary payment method is declined during an auto top-up or a usage charge, Nexus tries your additional payment method so your calls keep running.";

impl BillingPage {
    pub(super) fn render_methods(&self, billing: &Billing, org: &str, palette: Palette, cx: &mut Context<Self>) -> Div {
        let primary = billing.method.as_ref();
        let backups = billing.additional.is_some();
        let additional = billing.additional.as_ref().and_then(Option::as_ref);
        let busy = self.busy.is_some();
        let stripe = self.busy == Some(Busy::Stripe);
        let swapping = self.busy == Some(Busy::Backup);
        let button = |id: &'static str, label: &str, enabled: bool| {
            if enabled && !busy {
                ui::button(id, label.to_string(), palette)
            } else {
                ui::disabled_button(id, if stripe { "Opening Stripe…" } else { label }.to_string(), palette)
            }
        };
        let row = |name: &'static str, note: String| {
            h_flex()
                .gap(px(10.))
                .py(px(10.))
                .child(ui::two_lines(name, note, palette).flex_1())
        };
        let primary_row = row("Primary", primary.map(Method::short).unwrap_or_else(|| "None".into())).child(
            button(
                "billing-method-primary",
                if primary.is_some() { "Update" } else { "Add card" },
                true,
            )
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.card_setup(Deferred::default(), cx)))
            }),
        );
        let additional_row = match additional {
            Some(method) => Some(
                row("Additional", method.short())
                    .child(button("billing-method-backup", "Update", true).when(!busy, |button| {
                        button.on_click(
                            cx.listener(|this, _, _, cx| this.card_page(WaitKind::Backup, Deferred::default(), cx)),
                        )
                    }))
                    .child(if busy {
                        ui::disabled_button(
                            "billing-method-promote",
                            if swapping {
                                "Setting as primary…"
                            } else {
                                "Set as primary"
                            },
                            palette,
                        )
                    } else {
                        ui::ghost_button("billing-method-promote", "Set as primary", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.promote_backup(cx)))
                    })
                    .child(if busy {
                        ui::disabled_button("billing-method-remove", "Remove", palette)
                    } else {
                        ui::ghost_button("billing-method-remove", "Remove", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.removing_backup = true;
                                this.methods_note = None;
                                cx.notify();
                            },
                        ))
                    }),
            ),
            None if primary.is_some() && backups => Some(row("Additional", "None".into()).child(
                button("billing-method-backup", "Add a backup card", true).when(!busy, |button| {
                    button.on_click(
                        cx.listener(|this, _, _, cx| this.card_page(WaitKind::Backup, Deferred::default(), cx)),
                    )
                }),
            )),
            None => None,
        };
        let confirm = additional.filter(|_| self.removing_backup).map(|method| {
            let removing = self.busy == Some(Busy::Backup);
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
                        .child("Remove the additional card?"),
                )
                .child(ui::note(
                    format!(
                        "Stripe removes the {} from {org}. Nexus stops trying it when the primary is declined.",
                        method.sentence()
                    ),
                    palette,
                ))
                .children(
                    primary.map(|primary| ui::label(format!("The primary, {}, stays.", primary.short()), palette)),
                )
                .child(confirm_row(
                    ui::ghost_button("billing-method-remove-cancel", "Cancel", palette).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.removing_backup = false;
                            cx.notify();
                        },
                    )),
                    if busy {
                        ui::disabled_button(
                            "billing-method-remove-go",
                            if removing { "Removing…" } else { "Remove" },
                            palette,
                        )
                    } else {
                        ui::danger_button("billing-method-remove-go", "Remove", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.remove_backup(cx)))
                    },
                ))
        });
        v_flex()
            .child(ui::section_head("Payment method", palette))
            .child(primary_row)
            .children(additional_row)
            .children(confirm)
            .when(primary.is_some() && backups, |column| {
                column.child(ui::note(ADDITIONAL_NOTE, palette).pt(px(4.)))
            })
            .children(outcome(&self.methods_note, palette))
    }

    /// The backup card becomes the primary, and the primary the backup.
    pub(super) fn promote_backup(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Backup);
        self.methods_note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request_typed(Verb::Post, wire::PROMOTE_ADDITIONAL.into(), Some(json!({}))),
            |this, answer, cx| {
                this.busy = None;
                match answer {
                    Ok(_) => {
                        // The new primary is the one that was the backup.
                        let promoted = this
                            .billing()
                            .and_then(|billing| billing.additional.clone().flatten())
                            .map(|method| method.short());
                        this.methods_note = done(match promoted {
                            Some(short) => format!("{short} is now the primary."),
                            None => "The cards swapped.".into(),
                        });
                    }
                    Err(nexus_client::Error::Core(error))
                        if error.code.as_deref() == Some("no_additional_payment_method") =>
                    {
                        this.methods_note = done("There's no additional card any more. Billing is up to date.");
                    }
                    Err(error) => {
                        this.methods_note = failed(&format!(
                            "The cards didn't swap. Nothing changed. {}",
                            plain(&error.to_string())
                        ))
                    }
                }
                this.reload(cx);
            },
        );
    }

    /// Stripe removes the backup card; the primary stays.
    pub(super) fn remove_backup(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Backup);
        self.methods_note = None;
        cx.notify();
        fetch(
            cx,
            self.ctx
                .gateway
                .request(Verb::Delete, wire::ADDITIONAL_PAYMENT_METHOD.into(), None),
            |this, answer, cx| {
                this.busy = None;
                match answer {
                    Ok(_) => {
                        this.removing_backup = false;
                        this.methods_note = done("The additional card is removed.");
                    }
                    Err(error) => {
                        this.methods_note = failed(&format!(
                            "The additional card wasn't removed. Check billing before trying again. {}",
                            plain(&error)
                        ))
                    }
                }
                this.reload(cx);
            },
        );
    }
}
