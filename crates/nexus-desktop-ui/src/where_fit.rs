//! How the where line (project, section, machine) fits beside the launch chips under a new session's composer. The
//! line sheds names by the room it has, one [`Step`] at a time and always in the same order: first the machine's name
//! (its icon tells it apart), then the section's. Only then does the project truncate. A name stays while there is room
//! for it, whatever the box's width.
//!
//! Each frame shapes the names that may go (a layer in the where line) and measures what the strip's spacer has past
//! its minimum (a layer in the spacer). The spacer at its minimum means the left half is full: one more name goes. A
//! name comes back once the spacer has room for it and [`SLACK`] more, so a line at the edge does not flicker.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

/// The strip's spacer between its halves, at its narrowest (`Workspace::strip`).
pub const SPACER_MIN: f32 = 8.;
/// Extra room a name needs to come back.
const SLACK: f32 = 8.;
/// A where chip at its widest, and as its icon alone (`where_chip`).
const CHIP_MAX: f32 = 240.;
const ICON_CHIP: f32 = 28.;
/// A named chip around its name: 8 padding each side, the 14 icon and the 6 gap after it.
const NAMED_CHROME: f32 = 8. + 14. + 6. + 8.;
/// A menu's chip adds its chevron, after a 6 gap.
const CHEVRON: f32 = 6. + 14.;

/// How many names the where line has shed: none, the machine's, then the section's too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Step(u8);

impl Step {
    pub const FULL: Step = Step(0);
    pub const MACHINE: Step = Step(1);
    pub const SECTION: Step = Step(2);

    /// The machine chip shows its icon alone.
    pub fn machine_icon(self) -> bool {
        self >= Self::MACHINE
    }

    /// The section chip shows its icon alone.
    pub fn section_icon(self) -> bool {
        self >= Self::SECTION
    }
}

/// What naming each chip adds, over its icon alone: the machine's, then the section's. Zero for a chip the line lacks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extras {
    pub machine: f32,
    pub section: f32,
}

/// What naming a chip adds to the line, over its icon alone: `text` is its name's shaped width, `menu` whether it has a
/// chevron.
pub fn name_width(text: f32, menu: bool) -> f32 {
    let named = (NAMED_CHROME + text + if menu { CHEVRON } else { 0. }).min(CHIP_MAX);
    (named - ICON_CHIP).max(0.)
}

/// The step after `step`, from the last layout: `spare` is what the strip's spacer had past its minimum. A full line
/// sheds one more name; a line with room for the last name shed, and [`SLACK`] more, takes it back.
pub fn next(step: Step, spare: f32, extras: Extras) -> Step {
    if spare <= 0.5 {
        return Step((step.0 + 1).min(Step::SECTION.0));
    }
    let back = match step {
        Step::FULL => return step,
        Step::MACHINE => extras.machine,
        _ => extras.section,
    };
    if spare >= back + SLACK { Step(step.0 - 1) } else { step }
}

/// The where line's step, and what naming its chips adds, as the frames measure them.
#[derive(Clone, Default)]
pub struct WhereFit {
    step: Rc<Cell<Step>>,
    extras: Rc<Cell<Extras>>,
}

impl WhereFit {
    pub fn step(&self) -> Step {
        self.step.get()
    }

    /// A layer in the where line that shapes the names that may go and records what naming them adds: the `machine`
    /// names (each with whether its chip has a chevron) and the `section`'s.
    pub fn measure_names(&self, machine: Vec<(SharedString, bool)>, section: Option<SharedString>) -> impl IntoElement {
        let extras = self.extras.clone();
        canvas(
            move |_, window, _| {
                extras.set(Extras {
                    machine: machine
                        .iter()
                        .map(|(name, menu)| name_width(text_width(window, name), *menu))
                        .sum(),
                    section: section
                        .as_ref()
                        .map_or(0., |name| name_width(text_width(window, name), true)),
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// A layer in the strip's spacer that measures its room, steps the line, and draws the window again when the step
    /// changed. It draws after the where line, so this frame's names are shaped.
    pub fn measure_spare<V: 'static>(&self, cx: &mut Context<V>) -> impl IntoElement {
        let fit = self.clone();
        let view = cx.weak_entity();
        canvas(
            move |bounds, _, cx| {
                let spare = f32::from(bounds.size.width) - SPACER_MIN;
                let step = next(fit.step.get(), spare, fit.extras.get());
                if step != fit.step.get() {
                    fit.step.set(step);
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

/// A where chip's name, shaped at the chips' 13px.
fn text_width(window: &mut Window, text: &str) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let run = window.text_style().to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(text.to_string().into(), px(13.), &[run], None)
            .width,
    )
}

#[cfg(test)]
#[path = "where_fit_tests.rs"]
mod tests;
