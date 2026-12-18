//! A member's device reset, for owners and admins (`/v1/orgs/members/{userId}/device-reset`). It is for a person who
//! lost every device and has no recovery key. The row's "…" menu starts it, or cancels the one that waits. Gateway
//! answers the one-time claim code once, when the reset starts; the page shows it until it is closed.

use nexus_client::devices::{self as routes, Reset};

use super::*;

/// The reset of the member whose menu is open, and the code of the reset just started.
#[derive(Default)]
pub(super) struct MemberReset {
    /// The member's id, and their open reset once Gateway answered (`Some(None)`: none is open).
    pub(super) loaded: Option<(String, Option<Option<Reset>>)>,
    /// The member's name and the code to give them.
    pub(super) code: Option<(String, String)>,
    pub(super) copied: bool,
}

/// What the admin reads with the code.
pub(super) fn code_text(who: &str) -> String {
    format!("Give this code to {who} outside Nexus, for example on a call. It works once.")
}

/// A started reset, whether Gateway wraps it in `reset` or not.
pub(super) fn started(value: &Value) -> Option<Reset> {
    value
        .get("reset")
        .and_then(routes::reset)
        .or_else(|| routes::reset(value))
}

/// The menu line for a reset that waits.
pub(super) fn waiting_label(reset: &Reset) -> String {
    use chrono::TimeZone as _;
    let ready = chrono::Local
        .timestamp_millis_opt(reset.ready_at)
        .single()
        .map(|at| at.format("%b %-d, %H:%M").to_string())
        .unwrap_or_default();
    format!("Cancel device reset (ready {ready})")
}

impl MembersPage {
    /// Reads the open reset of the member whose menu opened. A Gateway without resets shows Reset devices; starting
    /// one then says why it can't.
    pub(super) fn load_member_reset(&mut self, user_id: String, cx: &mut Context<Self>) {
        self.device_reset.loaded = Some((user_id.clone(), None));
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Get, routes::member_reset(&user_id), None);
        super::super::fetch(cx, request, move |this, answer, _| {
            if this.device_reset.loaded.as_ref().map(|(id, _)| id) == Some(&user_id) {
                let open = answer.ok().and_then(|value| routes::open_reset(&value));
                this.device_reset.loaded = Some((user_id, Some(open)));
            }
        });
    }

    /// The member's open reset, once read.
    pub(super) fn member_reset(&self, user_id: &str) -> Option<&Reset> {
        match &self.device_reset.loaded {
            Some((id, Some(open))) if id == user_id => open.as_ref(),
            _ => None,
        }
    }

    pub(super) fn start_member_reset(&mut self, user_id: String, who: String, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.working = true;
        self.confirm = None;
        self.menu = None;
        self.outcome = None;
        self.device_reset.code = None;
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Post, routes::member_reset(&user_id), None);
        super::super::fetch(cx, request, move |this, answer, _| {
            this.working = false;
            match answer {
                Ok(value) => match started(&value).and_then(|reset| reset.claim_code) {
                    Some(code) => {
                        this.device_reset.code = Some((who, code));
                        this.device_reset.copied = false;
                    }
                    None => this.outcome = Outcome::done(format!("A device reset for {who} started.")),
                },
                Err(error) => {
                    this.outcome = Some(Outcome {
                        text: format!("The reset didn't start: {}", routes::refusal(&error)).into(),
                        error: true,
                    })
                }
            }
        });
        cx.notify();
    }

    pub(super) fn cancel_member_reset(&mut self, user_id: String, who: String, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.working = true;
        self.menu = None;
        self.outcome = None;
        let request = self
            .ctx
            .gateway
            .request_typed(Verb::Delete, routes::member_reset(&user_id), None);
        super::super::fetch(cx, request, move |this, answer, _| {
            this.working = false;
            this.device_reset.loaded = None;
            this.outcome = match answer {
                Ok(_) => Outcome::done(format!("The device reset for {who} is canceled.")),
                Err(error) => Some(Outcome {
                    text: format!("The reset wasn't canceled: {}", routes::refusal(&error)).into(),
                    error: true,
                }),
            };
        });
        cx.notify();
    }

    /// The row's menu item: Reset devices, or Cancel for a reset that waits.
    pub(super) fn reset_item(
        &self,
        ix: usize,
        member: &Member,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = member.user_id.clone();
        let who = member.who();
        if let Some(reset) = self.member_reset(&id) {
            return row::menu_item(
                SharedString::from(format!("members-reset-{ix}")),
                waiting_label(reset),
                false,
                0,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.cancel_member_reset(id.clone(), who.clone(), cx)))
            .into_any_element();
        }
        let confirming = self.confirm == Some(Confirm::Reset(id.clone()));
        row::menu_item(
            SharedString::from(format!("members-reset-{ix}")),
            if confirming {
                format!("Reset {}'s devices? Press again", short(&who))
            } else {
                "Reset devices…".into()
            },
            false,
            0,
            palette,
        )
        .text_color(palette.destructive)
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.confirm == Some(Confirm::Reset(id.clone())) {
                this.start_member_reset(id.clone(), who.clone(), cx);
            } else {
                this.confirm = Some(Confirm::Reset(id.clone()));
                cx.notify();
            }
        }))
        .into_any_element()
    }

    /// The code of the reset just started, with Copy and Done. Gateway shows it only this once.
    pub(super) fn render_reset_code(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let (who, code) = self.device_reset.code.clone()?;
        let copy_label = if self.device_reset.copied { "Copied" } else { "Copy" };
        Some(
            ui::card_frame(palette).mt(px(10.)).child(
                v_flex()
                    .gap(px(10.))
                    .p(px(16.))
                    .child(ui::setting_detail(code_text(&who), palette))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .font_family("monospace")
                                    .text_size(px(15.))
                                    .text_color(palette.foreground)
                                    .child(code.clone()),
                            )
                            .child(
                                ui::button("members-reset-copy", copy_label, palette).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                        this.device_reset.copied = true;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(ui::button("members-reset-done", "Done", palette).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.device_reset.code = None;
                                    cx.notify();
                                },
                            ))),
                    ),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{code_text, started, waiting_label};
    use serde_json::json;

    #[test]
    fn reads_the_started_reset_and_its_code_wrapped_or_not() {
        let reset = json!({ "id": "dr_1", "state": "waiting", "readyAt": 1, "claimCode": "K7QX-2M9P" });
        for answer in [reset.clone(), json!({ "reset": reset })] {
            let started = started(&answer).expect("reset");
            assert_eq!(started.claim_code.as_deref(), Some("K7QX-2M9P"));
        }
        assert!(started(&json!({})).is_none());
    }

    #[test]
    fn the_admin_reads_how_to_give_the_code() {
        assert_eq!(
            code_text("Ada"),
            "Give this code to Ada outside Nexus, for example on a call. It works once."
        );
        let waiting = started(&json!({ "id": "dr_1", "state": "waiting", "readyAt": 0 })).expect("reset");
        assert!(waiting_label(&waiting).starts_with("Cancel device reset (ready "));
    }
}
