use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_core::settings::Settings;
use nexus_workbench::WatchNoticeLimit;

use super::{Palette, SubsessionsPage, ui};

const LABEL: &str = "Wake-ups from finished commands";
const FIELD: &str = "watch-notice-limit";
const DETAIL: &str = "Applies to every local session. Set how many watched commands may wake it before you send a message. Enter a number or Unlimited.";

pub(super) struct WatchNoticeInput {
    number: Entity<InputState>,
    problem: Option<String>,
    confirming: bool,
    pub(super) queued: bool,
}

impl WatchNoticeInput {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SubsessionsPage>) -> (Self, Subscription) {
        let number = cx.new(|cx| InputState::new(window, cx).default_value(display(WatchNoticeLimit::default())));
        let subscription = cx.subscribe_in(
            &number,
            window,
            |page: &mut SubsessionsPage, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => page.commit_watch_notice_limit(window, cx),
                InputEvent::Change => {
                    page.watch_notice.problem = None;
                    page.watch_notice.confirming = false;
                    page.watch_notice.queued |= page.saving;
                    cx.notify();
                }
                _ => {}
            },
        );
        (
            Self {
                number,
                problem: None,
                confirming: false,
                queued: false,
            },
            subscription,
        )
    }

    pub(super) fn sync(&mut self, settings: &Settings, window: &mut Window, cx: &mut App) {
        self.confirming &= !settings.watch_notice_unlimited_confirmed;
        if !self.queued && !self.confirming && !self.number.read(cx).focus_handle(cx).is_focused(window) {
            self.show(settings.watch_notice_limit, window, cx);
            self.problem = None;
        }
    }

    pub(super) fn choose(
        &mut self,
        settings: &Settings,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<WatchNoticeLimit> {
        self.confirming = false;
        let limit = self.read(window, cx)?;
        self.confirming = limit == WatchNoticeLimit::UNLIMITED && !settings.watch_notice_unlimited_confirmed;
        (!self.confirming && limit != settings.watch_notice_limit).then_some(limit)
    }

    fn cancel(&mut self, limit: WatchNoticeLimit, window: &mut Window, cx: &mut App) {
        self.confirming = false;
        self.queued = false;
        self.show(limit, window, cx);
    }

    fn read(&mut self, window: &mut Window, cx: &mut App) -> Option<WatchNoticeLimit> {
        let limit = parse(self.number.read(cx).value().as_ref());
        self.problem = limit.is_none().then(|| {
            format!(
                "Enter a whole number from 1 to {}, or Unlimited.",
                WatchNoticeLimit::MAX
            )
        });
        if let Some(limit) = limit {
            self.show(limit, window, cx);
        }
        limit
    }

    fn show(&self, limit: WatchNoticeLimit, window: &mut Window, cx: &mut App) {
        let text = display(limit);
        if self.number.read(cx).value().as_ref() != text {
            self.number.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }
}

fn display(limit: WatchNoticeLimit) -> String {
    limit.cap().map_or_else(|| "Unlimited".into(), |cap| cap.to_string())
}

fn parse(text: &str) -> Option<WatchNoticeLimit> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("Unlimited") {
        Some(WatchNoticeLimit::UNLIMITED)
    } else {
        WatchNoticeLimit::try_from(Some(text.parse().ok()?)).ok()
    }
}

impl SubsessionsPage {
    fn commit_watch_notice_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            self.watch_notice.queued = true;
            return;
        }
        if self.locked() {
            return;
        }
        if let Some(limit) = self.watch_notice.choose(&self.settings, window, cx) {
            self.save_watch_notice_limit(limit, window.window_handle(), cx);
        }
        cx.notify();
    }

    pub(super) fn save_watch_notice_limit(
        &mut self,
        limit: WatchNoticeLimit,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.save(move |settings| save_choice(settings, limit), window, cx);
    }

    fn unlimited_confirmation(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let confirm = ui::button("watch-notice-confirm-unlimited", "Confirm", palette)
            .when(self.locked(), |button| button.opacity(0.55))
            .on_click(cx.listener(|page, _, window, cx| {
                if page.watch_notice.confirming && !page.locked() {
                    page.watch_notice.confirming = false;
                    page.save_watch_notice_limit(WatchNoticeLimit::UNLIMITED, window.window_handle(), cx);
                }
            }));
        let cancel = ui::button("watch-notice-cancel-unlimited", "Cancel", palette).on_click(cx.listener(
            |page, _, window, cx| {
                page.watch_notice.cancel(page.settings.watch_notice_limit, window, cx);
                cx.notify();
            },
        ));
        v_flex()
            .gap(px(8.))
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .child(ui::icon(Lucide::TriangleAlert, palette.waiting())),
                    )
                    .child(
                        div().flex_1().min_w(px(0.)).text_size(px(13.)).text_color(palette.foreground).child(
                            "With no limit, an agent that keeps waiting on commands can run and spend until you stop it.",
                        ),
                    ),
            )
            .child(h_flex().gap(px(8.)).child(confirm).child(cancel))
    }

    pub(super) fn watch_notice_row(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let control = div().w(px(110.)).child(
            Input::new(&self.watch_notice.number)
                .disabled(self.device.is_none() || !crate::desktop_settings::writable()),
        );
        let needs_restart = self.device.as_ref().is_some_and(|device| {
            matches!(
                (device.code)(cx).service,
                Some(nexus_remote::machine::Status::Connected { host, .. })
                    if !host.features.iter().any(|feature| {
                        feature == nexus_workbench::orchestra::WATCH_NOTICE_LIMIT_FEATURE
                    })
            )
        });
        let row = v_flex()
            .child(ui::setting(LABEL, DETAIL, control, palette))
            .when(self.watch_notice.confirming, |row| {
                row.child(self.unlimited_confirmation(palette, cx))
            })
            .children(
                self.watch_notice
                    .problem
                    .clone()
                    .map(|problem| ui::error_line(problem, palette)),
            )
            .when(needs_restart, |row| {
                row.child(ui::note(
                    "Restart the Nexus background service to apply the wake-up limit.",
                    palette,
                ))
            });
        match &self.device {
            Some(device) => {
                device
                    .settings_fields
                    .field(FIELD, row, Some(self.watch_notice.number.read(cx).focus_handle(cx)), cx)
            }
            None => row,
        }
    }
}

fn save_choice(settings: &mut Settings, limit: WatchNoticeLimit) {
    settings.watch_notice_limit = limit;
    settings.watch_notice_unlimited_confirmed |= limit == WatchNoticeLimit::UNLIMITED;
}

#[cfg(test)]
#[path = "watch_notice_tests.rs"]
mod tests;
