//! How an open Code session's top bar fits its width. A crowded bar used to run past the window's edge: its right side
//! kept its full width and cut the pull request and the Workbench's button. Now the bar sheds what it can in [`Step`]s,
//! one at a time and always in the same order, until its right side fits beside the title's floor.
//!
//! The right side holds little: the crew pill while its crew runs, the context meter, the pull requests, a cloud
//! session's Cloud button and the project commands. Where it runs and the git panel live in the title's menu.
//!
//! Each frame measures three widths (the bar's row, its right side and the tags beside the title) and shapes the texts
//! that collapse. The parts that never collapse are the right side's measured width less what the collapsing parts
//! drew in that frame, so the step depends on the room alone, never on the step drawn before it. A step that would grow
//! the bar again needs [`SLACK`] spare, so a bar at a step's edge does not flicker between two.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use super::Workspace;
use super::code_meter::METER_WIDTH;

/// The title keeps this much before the right side sheds anything; a shorter title keeps its own width.
pub(in crate::workspace) const TITLE_FLOOR: f32 = 180.;
/// Extra room a step must have to show more than the step drawn before it.
const SLACK: f32 = 8.;
/// The row's gap between its parts, and the right side's.
const ROW_GAP: f32 = 8.;
const FACTS_GAP: f32 = 4.;
/// The row's padding: 16 before the title, 4 after the right side.
const ROW_PAD: f32 = 20.;
/// The title's button around its text: its chevron, the gap before it and its padding, less the 6 it reaches back.
const TITLE_CHROME: f32 = 4. + 14. + 12. - 6.;

/// How far the bar has shed, from nothing (0) to its tightest. Each step keeps what the one before it shed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::workspace) struct Step(u8);

impl Step {
    pub(in crate::workspace) const FULL: Step = Step(0);
    pub(in crate::workspace) const TIGHTEST: Step = Step(2);

    fn all() -> impl Iterator<Item = Step> {
        (Self::FULL.0..=Self::TIGHTEST.0).map(Step)
    }

    /// 1: the crew pill says its count alone ("7"), not "7 agents running"; its tooltip still says it.
    pub(in crate::workspace) fn crew_words(self) -> bool {
        self.0 < 1
    }

    /// 2: the meter's share ("38%") goes; its bar stays, and its tooltip and card still say it.
    pub(in crate::workspace) fn meter_percent(self) -> bool {
        self.0 < 2
    }
}

/// The widths of what collapses, as shaped this frame. Each text is its shaped width, before truncation.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::workspace) struct Parts {
    /// The crew pill's words and its count alone, while the session's crew runs.
    pub(in crate::workspace) crew: Option<(f32, f32)>,
    /// The meter's share ("38%"), once the agent reports its context.
    pub(in crate::workspace) percent: Option<f32>,
}

impl Parts {
    /// What the collapsing parts take at `step`, with the gap after each. It mirrors `render_code_facts`.
    pub(in crate::workspace) fn width(&self, step: Step) -> f32 {
        let crew = self.crew.map_or(0., |(words, count)| {
            // Its 4 margin, 8 padding each side, the 13 icon, the 6 gap, then the right side's gap.
            4. + 16. + 13. + 6. + if step.crew_words() { words } else { count } + FACTS_GAP
        });
        // The meter: 8 padding each side and its bar, with its share after a gap when shown.
        let percent = self
            .percent
            .filter(|_| step.meter_percent())
            .map_or(0., |percent| 6. + percent);
        let meter = 16. + METER_WIDTH + percent + FACTS_GAP;
        crew + meter
    }
}

/// The first step whose parts fit in `room`. A step that shows more than `last` needs [`SLACK`] spare.
pub(in crate::workspace) fn fit(parts: &Parts, room: f32, last: Step) -> Step {
    Step::all()
        .find(|step| parts.width(*step) + if *step < last { SLACK } else { 0. } <= room)
        .unwrap_or(Step::TIGHTEST)
}

/// The step the bar draws, and the widths its frames measured.
#[derive(Default)]
pub(in crate::workspace) struct TitleFit {
    pub(in crate::workspace) step: Step,
    /// What the collapsing parts took in the frame drawn last.
    drawn: f32,
    /// The row's width, its right side's, and the tags' beside the title, as last laid out.
    pub(in crate::workspace) row: Rc<Cell<f32>>,
    pub(in crate::workspace) facts: Rc<Cell<f32>>,
    pub(in crate::workspace) tags: Rc<Cell<f32>>,
}

/// What the row has for the right side: its width less its padding, the title's share, the tags and the gaps. `tags`
/// is None when the title stands alone.
pub(in crate::workspace) fn facts_room(row: f32, title: f32, tags: Option<f32>) -> f32 {
    // The title, the tags, the spacer and the right side, with a gap between each.
    let gaps = ROW_GAP * if tags.is_some() { 3. } else { 2. };
    row - ROW_PAD - title.min(TITLE_FLOOR) - tags.unwrap_or(0.) - gaps
}

/// A layer that records its parent's width in `cell` and draws the workspace again when it changed.
pub(in crate::workspace) fn measure(cell: &Rc<Cell<f32>>, cx: &mut Context<Workspace>) -> impl IntoElement {
    let cell = cell.clone();
    let workspace = cx.weak_entity();
    canvas(
        move |bounds, _, cx| {
            let next = f32::from(bounds.size.width).round();
            if cell.get() != next {
                cell.set(next);
                cx.defer(move |cx| {
                    let _ = workspace.update(cx, |_, cx| cx.notify());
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

/// A text's width in the window's font, at `size`, in `family` when given.
pub(in crate::workspace) fn text_width(
    window: &mut Window,
    text: &str,
    size: f32,
    family: Option<&'static str>,
    weight: FontWeight,
) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut style = window.text_style();
    if let Some(family) = family {
        style.font_family = family.into();
    }
    style.font_weight = weight;
    let run = style.to_run(text.len());
    let line = window
        .text_system()
        .shape_line(text.to_string().into(), px(size), &[run], None);
    f32::from(line.width)
}

impl Workspace {
    /// Pick this frame's step for the open Code session's bar, from the last frame's measures and this frame's texts.
    pub(in crate::workspace) fn sync_title_fit(&mut self, window: &mut Window, cx: &App) {
        let super::View::Code(view) = &self.view else {
            return;
        };
        let Some(session) = self.session_by_id(&view.id) else {
            return;
        };
        let percent = super::code_meter::meter_words(super::code_meter::share(session.context));
        let crew = self.crew_pill_words();
        let tags = self.title_has_tags(session);
        let title = self.open_chat.head(cx).title().clone();
        let renaming = self
            .rename
            .as_ref()
            .is_some_and(|open| open.session(&session.id, true).is_some());
        let parts = Parts {
            crew: crew.map(|(words, count)| {
                (
                    text_width(window, &words, 11.5, None, FontWeight::MEDIUM),
                    text_width(window, &count, 11.5, None, FontWeight::MEDIUM),
                )
            }),
            percent: percent.map(|percent| text_width(window, &percent, 12., None, FontWeight::NORMAL)),
        };
        // A subsession's parent crumb sits before the title (`started_from.rs`): its text, its padding, the chevron and
        // the gaps around it, at most its cap.
        let crumb = self.started_from(session).map_or(0., |link| {
            (text_width(window, &link.label, 13., None, FontWeight::NORMAL) + 8.)
                .min(crate::workspace::started_from::CRUMB_MAX)
                + 2.
                + 12.
                + ROW_GAP
        });
        let title = if renaming {
            TITLE_FLOOR
        } else {
            text_width(window, &title, 13., None, FontWeight::MEDIUM) + TITLE_CHROME
        };
        let fit = &mut self.code_state.title_fit;
        // The parts that never collapse: the right side as drawn, less what the collapsing parts took in that frame.
        let fixed = (fit.facts.get() - fit.drawn).max(0.);
        let room = facts_room(fit.row.get(), title, tags.then(|| fit.tags.get())) - fixed - crumb;
        // Before the first layout the row is unknown: draw everything, and fit once it is measured.
        let step = if fit.row.get() > 0. {
            self::fit(&parts, room, fit.step)
        } else {
            Step::FULL
        };
        fit.step = step;
        fit.drawn = parts.width(step);
    }
}

#[cfg(test)]
#[path = "title_fit_tests.rs"]
mod layout_tests;

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude brings its own `test` attribute.
    use super::{Parts, ROW_GAP, ROW_PAD, SLACK, Step, TITLE_FLOOR, facts_room, fit};

    fn crowded() -> Parts {
        Parts {
            crew: Some((110., 7.)),
            percent: Some(24.),
        }
    }

    #[test]
    fn each_step_takes_no_more_than_the_one_before() {
        for parts in [crowded(), Parts::default()] {
            let widths: Vec<f32> = Step::all().map(|step| parts.width(step)).collect();
            assert!(widths.windows(2).all(|pair| pair[1] <= pair[0]), "{widths:?}");
        }
    }

    #[test]
    fn every_step_sheds_something_from_a_crowded_bar() {
        let parts = crowded();
        let widths: Vec<f32> = Step::all().map(|step| parts.width(step)).collect();
        assert!(widths.windows(2).all(|pair| pair[1] < pair[0]), "{widths:?}");
    }

    #[test]
    fn a_wide_room_sheds_nothing() {
        assert_eq!(fit(&crowded(), 10_000., Step::FULL), Step::FULL);
    }

    #[test]
    fn a_room_too_small_for_everything_draws_the_tightest() {
        assert_eq!(fit(&crowded(), 0., Step::FULL), Step::TIGHTEST);
        assert_eq!(fit(&crowded(), -50., Step::FULL), Step::TIGHTEST);
    }

    #[test]
    fn it_picks_the_first_step_that_fits() {
        let parts = crowded();
        for step in Step::all() {
            let room = parts.width(step);
            assert_eq!(fit(&parts, room, step), step, "exactly its width, from itself");
            if step > Step::FULL {
                assert_eq!(
                    fit(&parts, room, Step::FULL),
                    step,
                    "exactly its width, from a looser step"
                );
            }
        }
    }

    #[test]
    fn growing_again_needs_slack() {
        let parts = crowded();
        let tight = Step(2);
        let looser = Step(1);
        let room = parts.width(looser);
        // Exactly the looser step's width: from the tighter step, it stays.
        assert_eq!(fit(&parts, room, tight), tight);
        assert_eq!(fit(&parts, room + SLACK, tight), looser);
    }

    #[test]
    fn the_crew_sheds_its_words_before_the_meter_its_share() {
        let parts = crowded();
        assert!(Step(1).meter_percent() && !Step(1).crew_words());
        assert!(!Step::TIGHTEST.meter_percent());
        // The meter's bar stays at the tightest step: only its words go.
        assert_eq!(parts.width(Step(1)) - parts.width(Step(2)), 6. + 24.);
    }

    #[test]
    fn no_crew_and_no_context_shed_only_what_they_have() {
        let parts = Parts {
            crew: None,
            percent: None,
        };
        // Nothing to drop: every step takes the meter's bar alone.
        assert_eq!(parts.width(Step(0)), parts.width(Step::TIGHTEST));
        let parts = Parts {
            crew: None,
            percent: Some(24.),
        };
        assert_eq!(parts.width(Step(0)), parts.width(Step(1)));
        assert!(parts.width(Step(2)) < parts.width(Step(1)));
    }

    #[test]
    fn the_title_keeps_its_floor_or_its_own_width() {
        assert_eq!(
            facts_room(1000., 400., None),
            1000. - ROW_PAD - TITLE_FLOOR - 2. * ROW_GAP
        );
        assert_eq!(facts_room(1000., 100., None), 1000. - ROW_PAD - 100. - 2. * ROW_GAP);
        assert_eq!(
            facts_room(1000., 100., Some(60.)),
            1000. - ROW_PAD - 100. - 60. - 3. * ROW_GAP
        );
    }
}
