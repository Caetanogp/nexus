//! The set-up dialog's "Setting up" step (design `pag_i8xeH4ovaaSN`, board TC1): after the clones, the project's setup
//! runs once in its folder (`folder_setup_run.rs`). Its row turns from waiting to a spinner, then done. A failed setup
//! says "Setup failed: see the log", with View log; the session starts anyway.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::folder_setup::FolderRun;

use super::glyph;
use crate::palette::Palette;

/// Where the setup stands in the dialog.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum SetupStep {
    /// The clones are not all in yet.
    Waiting,
    Running,
    /// Nothing to run here: the Nexus default on Windows, where scripts run in `cmd`.
    Skipped,
    Ended(FolderRun),
}

impl SetupStep {
    pub fn ended(&self) -> bool {
        matches!(self, SetupStep::Skipped | SetupStep::Ended(_))
    }

    pub fn failed(&self) -> bool {
        matches!(self, SetupStep::Ended(run) if run.failed())
    }

    pub fn log(&self) -> Option<&str> {
        match self {
            SetupStep::Ended(run) => Some(&run.log),
            _ => None,
        }
    }
}

/// The step's row under the repositories: a mark, "Setting up", and its state's word.
pub(super) fn setup_row(step: &SetupStep, palette: Palette) -> Stateful<Div> {
    let (mark, word): (AnyElement, &str) = match step {
        SetupStep::Waiting => (
            glyph(Lucide::Circle, palette.faint).size(px(14.)).into_any_element(),
            "waiting",
        ),
        SetupStep::Running => (
            spinner("clone-here-setup-spinner", palette).into_any_element(),
            "running",
        ),
        SetupStep::Skipped => (
            glyph(Lucide::Minus, palette.faint).size(px(14.)).into_any_element(),
            "skipped",
        ),
        SetupStep::Ended(run) if run.failed() => (
            glyph(Lucide::X, palette.foreground).size(px(14.)).into_any_element(),
            "failed",
        ),
        SetupStep::Ended(_) => (
            glyph(Lucide::Check, palette.foreground)
                .size(px(14.))
                .into_any_element(),
            "done",
        ),
    };
    let waiting = *step == SetupStep::Waiting;
    h_flex()
        .id("clone-here-setup-step")
        .debug_selector(|| "clone-here-setup-step".into())
        .h(px(36.))
        .px(px(12.))
        .gap(px(8.))
        .border_t_1()
        .border_color(palette.border)
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .when(waiting, |name| name.text_color(palette.faint))
                .child("Setting up"),
        )
        .child(div().text_size(px(12.)).text_color(palette.faint).child(word))
}

/// A turning mark, as other waits in the window show it: the setup step's, and each repository's while it clones.
pub(super) fn spinner(id: impl Into<ElementId>, palette: Palette) -> impl IntoElement {
    gpui_kit::component::Icon::new(Lucide::LoaderCircle)
        .size(px(14.))
        .text_color(palette.muted)
        .with_animation(
            id,
            Animation::new(std::time::Duration::from_millis(1000))
                .repeat()
                .with_max_fps(crate::motion::LOOP_FPS),
            |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
        )
}

/// "Setup failed: see the log", with View log, and the log under it while shown.
pub(super) fn setup_failed(log: &str, shown: bool, view: AnyElement, palette: Palette) -> Div {
    let line = h_flex()
        .debug_selector(|| "clone-here-setup-failed".into())
        .gap(px(8.))
        .child(glyph(Lucide::X, palette.foreground).size(px(14.)))
        .child(div().flex_1().text_size(px(12.5)).child("Setup failed: see the log"))
        .child(view);
    v_flex().mt(px(12.)).gap(px(8.)).child(line).when(shown, |failed| {
        failed.child(log_box("clone-here-setup-log", log, palette))
    })
}

/// The end of a run's output, read-only and monospaced, as the script box shows a script.
pub(in crate::workspace) fn log_box(id: &'static str, log: &str, palette: Palette) -> Stateful<Div> {
    let text = if log.trim().is_empty() {
        "(It printed nothing.)"
    } else {
        log
    };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .max_h(px(240.))
        .overflow_y_scroll()
        .px(px(14.))
        .py(px(12.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.border)
        .bg(palette.raised)
        .font_family(crate::pages::ui::MONO)
        .text_size(px(12.))
        .text_color(palette.muted)
        .whitespace_normal()
        .children(text.lines().map(|line| div().child(line.to_string())))
}
