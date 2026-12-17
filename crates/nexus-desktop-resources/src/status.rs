//! What the page is still reading, and when it is done (design page "Resources: loading states", boards L1–L4 and
//! DL1–DL2). Each tab says it in two places: its count in the tab row (a number, or a ring while it measures) and a
//! status at the tab row's right end ("Measuring memory and CPU…", "Live · every 2 s", "Measured 6 min ago").
//!
//! The tabs fill these in `sessions_tab.rs` ([`ResourcesPage::sessions_count`], [`ResourcesPage::sessions_status`])
//! and `disk_tab.rs` ([`ResourcesPage::disk_count`], [`ResourcesPage::disk_status`]). The page only draws them.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, SharedString, div, px};
use nexus_desktop_ui::palette::Palette;

/// A tab's count in the tab row.
#[derive(Clone, Debug, PartialEq)]
pub enum TabCount {
    /// Nothing yet: the tab is still reading what it would count.
    Hidden,
    /// The final count: "5", "61.4 GB".
    Text(SharedString),
    /// Still measuring: the share done (0 to 1), drawn as a ring. None draws an empty ring.
    Progress(Option<f32>),
}

/// What a status's link does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusAction {
    /// Read the session list and sample again ("Try again").
    RetrySessions,
    /// Drop the cached sizes and measure every worktree again ("Measure again", "Try again").
    MeasureDiskAgain,
}

/// The status at the tab row's right end.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadStatus {
    /// Still reading. `progress` is the share done (0 to 1) when known; None spins.
    Working { text: SharedString, progress: Option<f32> },
    /// Everything shown is read: "Live · every 2 s", "Measured 6 min ago".
    Done {
        text: SharedString,
        action: Option<(SharedString, StatusAction)>,
    },
    /// A read failed, or this computer can't measure it.
    Problem {
        text: SharedString,
        action: Option<(SharedString, StatusAction)>,
    },
}

/// A 12 px ring: the hairline track, and the share done over it in `muted`. Data, not decoration.
pub fn progress_ring(done: Option<f32>, palette: Palette) -> impl IntoElement {
    let done = done.unwrap_or(0.).clamp(0., 1.);
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = 4.5_f32;
            for (fraction, color) in [(1., palette.border), (done, palette.muted)] {
                if fraction <= 0. {
                    continue;
                }
                let mut path = gpui_kit::PathBuilder::stroke(px(1.5));
                for step in 0..=64 {
                    let angle = -std::f32::consts::FRAC_PI_2 + fraction * std::f32::consts::TAU * step as f32 / 64.;
                    let point =
                        gpui_kit::point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                    if step == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(12.))
    .flex_none()
}

/// A faint bar where a number will land (board L1). It is still: a breathing bar would ask the window for a frame
/// every tick and draw the whole page again.
pub fn placeholder(width: f32, height: f32, palette: Palette) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px((height / 2.).min(6.)))
        .bg(palette.selected)
}

/// The status's look, without its link: the page adds the link's click.
pub fn status_body(status: &LoadStatus, palette: Palette) -> (Div, Option<(SharedString, StatusAction)>) {
    let row = h_flex()
        .debug_selector(|| "resources-status".into())
        .flex_none()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(palette.faint);
    match status {
        LoadStatus::Working { text, progress } => {
            (row.child(progress_ring(*progress, palette)).child(text.clone()), None)
        }
        LoadStatus::Done { text, action } | LoadStatus::Problem { text, action } => {
            (row.child(text.clone()), action.clone())
        }
    }
}

/// The tab row's count for `count`, or nothing.
pub fn count_element(count: &TabCount, palette: Palette) -> Option<AnyElement> {
    match count {
        TabCount::Hidden => None,
        TabCount::Text(text) if text.is_empty() => None,
        TabCount::Text(text) => Some(
            div()
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(text.clone())
                .into_any_element(),
        ),
        TabCount::Progress(done) => Some(progress_ring(*done, palette).into_any_element()),
    }
}
