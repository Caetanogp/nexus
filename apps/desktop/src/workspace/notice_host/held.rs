//! The notice that Nexus servers hold the organization's Remote control sessions (`services/held_sessions.rs`), at the
//! foot of the window. It shows while the window has no notice of its own and the Gateway sends no notice, over every
//! page, Settings included.
//!
//! An owner or admin of a company organization gets Keep end-to-end encryption and Start now. Another member gets the
//! text alone. A personal account gets the text and the privacy policy. Dismiss hides it on this computer for this
//! organization, until the Gateway sends a new date.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::NoticeHost;
use crate::i18n::tr;
use crate::pages::ui;
use crate::palette::Palette;
use crate::services::held_sessions::{self, Feed, Kind, Shown};
use crate::workspace::glass::FloatingGround;

/// The notice's text in the interface's language, with the date in this computer's time zone.
pub(super) fn text(shown: &Shown) -> String {
    if shown.kind == Kind::Personal {
        return tr("Nexus servers store your remote control sessions, encrypted at rest. Organizations that keep end-to-end encryption are not affected.").to_string();
    }
    match shown.held_from.and_then(|at| held_sessions::date(at, &chrono::Local)) {
        Some(date) => tr("From {date}, Nexus servers will store your organization's remote control sessions, encrypted at rest. This lets you read and steer sessions from any device, even when the computer is asleep. Organizations that keep end-to-end encryption are not affected: Nexus servers store none of their sessions.").replace("{date}", &date),
        None => tr("Soon Nexus servers will store your organization's remote control sessions, encrypted at rest. This lets you read and steer sessions from any device, even when the computer is asleep. Organizations that keep end-to-end encryption are not affected: Nexus servers store none of their sessions.").to_string(),
    }
}

impl NoticeHost {
    /// Show the held-session notice as the reader learns more.
    pub(super) fn follow_held_sessions(&mut self, cx: &mut Context<Self>) {
        let mut changes = held_sessions::subscribe();
        let now = changes.borrow_and_update().clone();
        self.set_held(now, cx);
        self._held_watch = Some(cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let feed = changes.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.set_held(feed, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    pub(super) fn set_held(&mut self, feed: Feed, cx: &mut Context<Self>) {
        if self.held != feed {
            self.held = feed;
            cx.notify();
        }
    }

    /// The organization this window shows, and whether the person is its owner or an admin. None while signed out.
    pub(in crate::workspace) fn set_held_scope(&mut self, scope: Option<(String, bool)>, cx: &mut Context<Self>) {
        if self.held_scope != scope {
            self.held_scope = scope;
            cx.notify();
        }
    }

    /// The notice to draw, with its Dismiss key: while no notice of this window's is on screen or leaving.
    pub(super) fn held_on_screen(&self) -> Option<(Shown, String)> {
        if self.list.current().is_some() || self.motion.visible() {
            return None;
        }
        let (org, admin) = self.held_scope.as_ref()?;
        let shown = held_sessions::shown(self.held.encryption.as_ref(), *admin)?;
        let key = held_sessions::dismiss_key(org, &shown);
        (!self.held.dismissed.contains(&key)).then_some((shown, key))
    }

    /// The notice, at the foot of the window: its text, its choices or its link, and Dismiss.
    pub(super) fn held_card(&self, width: f32, palette: Palette, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let (shown, key) = self.held_on_screen()?;
        let busy = self.held.choosing;
        let choice = |id: &'static str, label: SharedString, end_to_end: bool, primary: bool| {
            if busy {
                ui::disabled_button(id, label, palette)
            } else if primary {
                ui::primary_button(id, label, palette).on_click(move |_, _, _| held_sessions::choose(end_to_end))
            } else {
                ui::button(id, label, palette).on_click(move |_, _, _| held_sessions::choose(end_to_end))
            }
        };
        let mut actions = h_flex().gap(px(8.)).justify_end().flex_wrap();
        match shown.kind {
            Kind::Decide => {
                actions = actions
                    .child(choice("wb-held-keep", tr("Keep end-to-end encryption"), true, true))
                    .child(choice("wb-held-start", tr("Start now"), false, false));
            }
            Kind::Personal => {
                actions = actions.child(
                    ui::button("wb-held-privacy", tr("Read more in our privacy policy."), palette)
                        .on_click(|_, _, cx| crate::external_link::open(held_sessions::PRIVACY_POLICY_URL, cx)),
                );
            }
            Kind::Inform => {}
        }
        actions = actions.child(
            ui::button("wb-held-dismiss", "Dismiss", palette)
                .on_click(move |_, _, _| held_sessions::dismiss(key.clone())),
        );
        let card = v_flex()
            .id("wb-held-notice")
            .debug_selector(|| "held-notice-card".into())
            .occlude()
            .max_w(px(width))
            .gap(px(8.))
            .py(px(10.))
            .px(px(12.))
            .rounded(px(12.))
            .floating_ground(12.0, palette.pop, true, &palette)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(13.))
            .text_color(palette.foreground)
            .child(
                h_flex()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .items_start()
                    .child(
                        div()
                            .flex_none()
                            .mt(px(6.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(palette.faint),
                    )
                    .child(div().min_w(px(0.)).child(SharedString::from(text(&shown)))),
            )
            .when(self.held.failed, |card| {
                card.child(
                    div()
                        .text_color(palette.destructive)
                        .child(tr("Nexus did not save your choice. Try again.")),
                )
            })
            .child(actions);
        Some(
            deferred(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(16.))
                    .px(px(16.))
                    .justify_center()
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
