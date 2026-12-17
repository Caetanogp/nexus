//! Devices waiting for the person's session keys on this computer. Session sync gives a device that joined the
//! person's trusted devices no key until the person allows it here (`nexus_workbench::session_sync::holder_notice`).
//! The card shows each waiting device's name and its code, computed here from its keys, with Allow and Don't allow.
//! A refused device gets no key from this computer. The answers live in the app's session sync key store, which the
//! engine reads on its next pass. The words are the ones every shell shares (`holder_notice::copy`).

use nexus_workbench::session_sync::holder_notice::{self, Notice, copy};

use super::view::{actions_footer, code_groups};
use super::*;

/// The waiting devices, with the key store owner they were read for.
pub(super) type KeyNotices = Load<(String, Vec<Notice>)>;

impl DevicesPage {
    /// Reads the devices waiting for this person's answer, once this device is trusted.
    pub(super) fn load_key_notices(&mut self, cx: &mut Context<Self>) {
        if !self.me().is_some_and(|me| status(me, now_ms()) == Status::Trusted) {
            return;
        }
        let gateway = self.ctx.gateway.url().to_string();
        let whoami = self
            .ctx
            .gateway
            .request(Verb::Get, nexus_client::devices::WHOAMI.into(), None);
        cx.spawn(async move |this, cx| {
            let read = match whoami.await.and_then(|whoami| approver::owner(&gateway, &whoami)) {
                Ok(owner) => {
                    off_thread(move || {
                        let waiting = holder_notice::waiting(&approver::store()?, &owner)
                            .map_err(|error| error.message().to_string())?;
                        Ok((owner, waiting))
                    })
                    .await
                }
                Err(error) => Err(error),
            };
            this.update(cx, |page, cx| {
                page.key_notices = match read {
                    Ok(read) => Load::Ready(read),
                    Err(error) => Load::Failed(error.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The person approved `device` on this computer after comparing its code: record that it may get session keys
    /// from here, so the card does not ask again. A failure leaves the card to ask.
    pub(super) fn allow_approved(&mut self, device: Device, cx: &mut Context<Self>) {
        let gateway = self.ctx.gateway.url().to_string();
        let whoami = self
            .ctx
            .gateway
            .request(Verb::Get, nexus_client::devices::WHOAMI.into(), None);
        cx.spawn(async move |_, _| {
            if let Ok(owner) = whoami.await.and_then(|whoami| approver::owner(&gateway, &whoami)) {
                let _ = off_thread(move || {
                    holder_notice::allow_approved(
                        &approver::store()?,
                        &owner,
                        &device.id,
                        &device.name,
                        &device.encryption_key,
                        &device.signing_key,
                    )
                    .map_err(|error| error.message().to_string())
                })
                .await;
            }
        })
        .detach();
    }

    /// The person allowed or refused a waiting device, by the code the card showed.
    pub(super) fn answer_key_notice(&mut self, notice: Notice, allow: bool, cx: &mut Context<Self>) {
        let Load::Ready((owner, _)) = &self.key_notices else {
            return;
        };
        if self.busy {
            return;
        }
        let owner = owner.clone();
        self.busy = true;
        self.outcome = None;
        cx.spawn(async move |this, cx| {
            let recorded = off_thread(move || {
                holder_notice::answer(&approver::store()?, &owner, &notice.id, &notice.code, allow)
                    .map_err(|error| error.message().to_string())
            })
            .await;
            this.update(cx, |page, cx| {
                page.busy = false;
                match recorded {
                    Ok(answered) => {
                        let done = if allow { copy::ALLOWED } else { copy::REFUSED };
                        page.outcome = Some((Part::KeyNotices, done.into(), false));
                        if let Load::Ready((_, waiting)) = &mut page.key_notices {
                            waiting.retain(|notice| notice.id != answered.id);
                        }
                        // Session sync reads the answer on its next pass: an allowed device gets every key then.
                        if allow {
                            page.key_changed(cx);
                        }
                    }
                    Err(error) => page.outcome = Some((Part::KeyNotices, error, true)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// One card per waiting device: its name, its code in a well, what allowing means, and the two answers.
    pub(super) fn render_key_notices(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Load::Ready((_, waiting)) = &self.key_notices else {
            return None;
        };
        if waiting.is_empty() {
            return None;
        }
        let p = palette(cx);
        let mut column = v_flex().child(ui::group_head(copy::TITLE, p));
        for notice in waiting {
            let name = if notice.name.is_empty() {
                "Unnamed device".to_string()
            } else {
                notice.name.clone()
            };
            let code = h_flex()
                .mx(px(16.))
                .mb(px(14.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(ui::inset(p))
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(ui::label("Code", p))
                        .child(code_groups(&notice.code, 13., p)),
                );
            let buttons = if self.busy {
                h_flex().child(ui::disabled_button(
                    SharedString::from(format!("devices-holder-busy-{}", notice.id)),
                    "Saving…",
                    p,
                ))
            } else {
                let (allow, refuse) = (notice.clone(), notice.clone());
                h_flex()
                    .gap(px(8.))
                    .child(
                        ui::ghost_button(
                            SharedString::from(format!("devices-holder-refuse-{}", notice.id)),
                            copy::REFUSE,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.answer_key_notice(refuse.clone(), false, cx))),
                    )
                    .child(
                        ui::primary_button(
                            SharedString::from(format!("devices-holder-allow-{}", notice.id)),
                            copy::ALLOW,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.answer_key_notice(allow.clone(), true, cx))),
                    )
            };
            column = column.child(
                ui::card_frame(p)
                    .child(
                        ui::card_row()
                            .child(ui::icon_tile(Lucide::KeyRound, p))
                            .child(ui::two_lines(name, copy::ABOUT, p).flex_1())
                            .child(ui::status("Waiting", p.waiting(), p)),
                    )
                    .child(code)
                    .child(actions_footer(notice.compare(), buttons, p)),
            );
        }
        Some(column)
    }
}
