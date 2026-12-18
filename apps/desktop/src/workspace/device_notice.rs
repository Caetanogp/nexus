//! The new-device card (`pages::read_notices`): when a device signed in to the person's account in the last 7 days,
//! each app window shows one card at its bottom center, "New device: Ada's iPhone, Mexico, 5 min ago", with "Not me,
//! remove it" and "It was me". Both sign with this computer's key. A computer that is not a trusted device says to
//! answer from one. The notices are read at sign-in and every [`POLL`] after. The card is its own view: the window
//! tells it about a sign-in ([`DeviceNotice::watch`]) and a sign-out ([`DeviceNotice::forget`]), and draws it.

use std::time::Duration;

use crate::gateway::account::AccountGateway;
use crate::pages::{ACT_ELSEWHERE, DeviceNotices, NoticeAnswer, ui};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

const WIDTH: f32 = 480.;
const OFFSET: f32 = 20.;
/// How often an open window reads the notices again.
const POLL: Duration = Duration::from_secs(10 * 60);

/// The card's state in one app window.
#[derive(Default)]
pub struct DeviceNotice {
    /// The signed-in account the card reads for; `None` once signed out.
    account: Option<AccountGateway>,
    shown: DeviceNotices,
    busy: bool,
    problem: Option<SharedString>,
    /// Whether this window's poll loop runs. It starts once and stops with the view.
    watching: bool,
    /// How many reads the view started, for tests.
    #[cfg(test)]
    reads: usize,
}

impl DeviceNotice {
    /// After a sign-in: read the notices now, and start the view's one loop that reads them every [`POLL`].
    /// A window with no account reads nothing.
    pub(super) fn watch(&mut self, account: Option<AccountGateway>, cx: &mut Context<Self>) {
        self.account = account;
        self.read_once(cx);
        if std::mem::replace(&mut self.watching, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |notice, cx| notice.read_once(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// After a sign-out: read nothing more, and show no card of the old account.
    pub(super) fn forget(&mut self, cx: &mut Context<Self>) {
        *self = Self {
            watching: self.watching,
            #[cfg(test)]
            reads: self.reads,
            ..Self::default()
        };
        cx.notify();
    }

    /// Whether the card has a notice to show.
    pub(super) fn showing(&self) -> bool {
        !self.shown.notices.is_empty()
    }

    fn read_once(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.reads += 1;
        }
        let Some(account) = self.account.clone() else {
            return;
        };
        let read = crate::pages::read_notices(account, cx);
        cx.spawn(async move |this, cx| {
            // An older Gateway (404) or a failed read keeps what the card shows. A read that ends after a sign-out
            // shows nothing.
            if let Ok(shown) = read.await {
                this.update(cx, |notice, cx| {
                    if notice.account.is_some() {
                        notice.shown = shown;
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn answer(&mut self, device_id: String, answer: NoticeAnswer, cx: &mut Context<Self>) {
        let Some(account) = self.account.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.problem = None;
        let sent = crate::pages::answer_notice(account, device_id.clone(), answer, cx);
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            this.update(cx, |notice, cx| {
                notice.busy = false;
                match sent {
                    Ok(()) => notice.shown.notices.retain(|each| each.device_id != device_id),
                    Err(problem) => notice.problem = Some(problem.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// The newest notice, at the window's bottom center. The window draws it only while [`DeviceNotice::showing`], and
/// after the withdrawn-build notice.
impl Render for DeviceNotice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(notice) = self.shown.notices.first() else {
            return div().into_any_element();
        };
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        let line = notice.line(nexus_workbench::now_ms());
        let id = notice.device_id.clone();
        let buttons = if !self.shown.can_act {
            None
        } else if self.busy {
            Some(h_flex().child(ui::disabled_button("device-notice-busy", "Sending…", palette)))
        } else {
            let (mine, not_mine) = (id.clone(), id);
            Some(
                h_flex()
                    .gap(px(8.))
                    .child(
                        ui::danger_button("device-notice-remove", "Not me, remove it", palette).on_click(
                            cx.listener(move |this, _, _, cx| this.answer(not_mine.clone(), NoticeAnswer::NotMe, cx)),
                        ),
                    )
                    .child(ui::button("device-notice-mine", "It was me", palette).on_click(
                        cx.listener(move |this, _, _, cx| this.answer(mine.clone(), NoticeAnswer::ItWasMe, cx)),
                    )),
            )
        };
        let note = match (&self.problem, self.shown.can_act) {
            (Some(problem), _) => Some((problem.clone(), true)),
            (None, false) => Some((ACT_ELSEWHERE.into(), false)),
            (None, true) => None,
        };
        let card = v_flex()
            .id("device-notice")
            .debug_selector(|| "device-notice".into())
            .occlude()
            .w(px(WIDTH))
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(palette.raised)
            .border_1()
            .border_color(palette.warning)
            .shadow(palette.pop_shadow(palette.border))
            .text_color(palette.foreground)
            .child(
                h_flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        ui::icon(Lucide::TriangleAlert, palette.warning)
                            .size(px(16.))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(line),
                    ),
            )
            .when_some(note, |card, (text, error)| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(if error { palette.destructive } else { palette.muted })
                        .child(text),
                )
            })
            .when_some(buttons, |card, buttons| card.child(buttons.justify_end()));
        deferred(
            h_flex()
                .absolute()
                .bottom(px(OFFSET))
                .left_0()
                .right_0()
                .justify_center()
                .child(div().max_w(relative(0.94)).child(card)),
        )
        .with_priority(2)
        .into_any_element()
    }
}

#[cfg(test)]
#[path = "device_notice_tests.rs"]
mod tests;
