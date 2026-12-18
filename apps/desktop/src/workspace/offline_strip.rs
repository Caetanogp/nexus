//! The Shell's one offline strip: full width directly under the title bar, never inside a pane, a wifi-off mark and
//! "You're offline. " plus one sentence.
//! It looks like the limit banner: a raised box with a ring in the waiting colour.
//!
//! Whether to show it is `services/connectivity.rs` (Gateway calls kept failing). Which sentence it says follows where the open
//! session runs: this computer, a paired computer, or a cloud machine. A screen that knows better passes its own
//! sentence with [`OfflineStrip::say`].

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use crate::pages::ui;
use crate::palette::Palette;
use crate::tokens::radius;

use crate::connectivity::enabled;

/// Where the open session runs, which decides the default sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    /// This computer, or no session open.
    Local,
    /// A paired computer, by name.
    Paired(String),
    /// A cloud machine.
    Cloud,
}

const LEAD: &str = "You're offline.";

/// The canon's default sentence for `place`.
pub fn sentence(place: &Where) -> String {
    match place {
        Where::Local => "Sessions on this computer keep running; the rest reconnect when you're back.".into(),
        Where::Paired(machine) => format!("Sessions on {machine} keep running; this view reconnects when you're back."),
        Where::Cloud => "Your cloud sessions keep running. Nexus reconnects when you're back.".into(),
    }
}

/// The strip's whole text: the lead, then `own` (a screen's sentence) when it gave one, else the default for `place`.
pub fn copy(own: Option<&str>, place: &Where) -> String {
    let tail = own
        .filter(|own| !own.trim().is_empty())
        .map_or_else(|| sentence(place), str::to_string);
    format!("{LEAD} {tail}")
}

/// The strip's state in one app window.
#[derive(Default)]
pub struct OfflineStrip {
    offline: bool,
    own: Option<SharedString>,
    _watch: Option<Task<()>>,
}

impl OfflineStrip {
    /// Watches `services/connectivity.rs`; a quick panel window has no strip.
    pub(super) fn new(panel: bool, cx: &mut Context<Workspace>) -> Self {
        if panel || !enabled() {
            return Self::default();
        }
        let mut strip = Self {
            offline: crate::connectivity::now().0,
            ..Self::default()
        };
        let mut changes = crate::connectivity::subscribe();
        strip._watch = Some(cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                // Failures may need time to count as offline: look again when they are old enough.
                loop {
                    let (offline, wait) = crate::connectivity::now();
                    let updated = this.update(cx, |workspace, cx| {
                        if workspace.prompts.offline_strip.offline != offline {
                            workspace.prompts.offline_strip.offline = offline;
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        return;
                    }
                    let Some(wait) = wait else { break };
                    cx.background_executor().timer(wait).await;
                }
            }
        }));
        strip
    }

    /// Say `sentence` instead of the default one (`None`: the default again). For a screen that knows what keeps
    /// running while offline better than the Shell does.
    #[allow(dead_code)] // waits for the first screen that has its own sentence
    pub fn say(&mut self, sentence: Option<impl Into<SharedString>>) {
        self.own = sentence.map(Into::into);
    }
}

impl Workspace {
    /// Where the open session runs.
    fn offline_place(&self) -> Where {
        let super::View::Code(view) = &self.view else {
            return Where::Local;
        };
        if self
            .cloud_ui
            .sessions
            .machines()
            .iter()
            .any(|machine| machine.holds_session(&view.id))
        {
            return Where::Cloud;
        }
        match self.machine_source.machine_of(&view.id) {
            Some(machine) if self.machine_source.is_cloud(&machine) => Where::Cloud,
            Some(machine) => Where::Paired(
                self.servers
                    .iter()
                    .find(|server| server.id == machine)
                    .map_or(machine, |server| server.name.clone()),
            ),
            None => Where::Local,
        }
    }

    /// The strip between the title bar and the panes, while the app is offline.
    pub(super) fn render_offline_strip(&self, palette: Palette) -> Option<AnyElement> {
        if !enabled() || !self.prompts.offline_strip.offline {
            return None;
        }
        let text = copy(self.prompts.offline_strip.own.as_deref(), &self.offline_place());
        Some(
            h_flex()
                .id("offline-strip")
                .debug_selector(|| "offline-strip".into())
                .flex_none()
                .items_center()
                .gap(px(12.))
                .mx(px(16.))
                .mb(px(4.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(radius::CONTROL))
                .bg(palette.raised)
                .border_1()
                .border_color(palette.status_waiting)
                .text_size(px(13.5))
                .text_color(palette.foreground)
                .child(ui::icon(Lucide::WifiOff, palette.icon).size(px(16.)).flex_none())
                .child(div().flex_1().min_w(px(0.)).child(text))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "offline_strip_tests.rs"]
mod tests;
