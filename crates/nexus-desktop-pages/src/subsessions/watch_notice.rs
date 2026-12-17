use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_core::settings::Settings;
use nexus_workbench::WatchNoticeLimit;

use super::{Palette, SubsessionsPage, ui};

const LABEL: &str = "Wake-ups from finished commands";
const FIELD: &str = "watch-notice-limit";
const DETAIL: &str = "Applies to every local session. Unlimited by default: each watched command wakes the session when it finishes. Enter a number to limit wake-ups between your messages.";

pub(super) struct WatchNoticeInput {
    number: Entity<InputState>,
    problem: Option<String>,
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
                queued: false,
            },
            subscription,
        )
    }

    pub(super) fn sync(&mut self, settings: &Settings, window: &mut Window, cx: &mut App) {
        if !self.queued && !self.number.read(cx).focus_handle(cx).is_focused(window) {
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
        let limit = self.read(window, cx)?;
        (limit != settings.watch_notice_limit).then_some(limit)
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
        self.save(move |settings| settings.watch_notice_limit = limit, window, cx);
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

#[cfg(test)]
#[path = "watch_notice_tests.rs"]
mod tests;
