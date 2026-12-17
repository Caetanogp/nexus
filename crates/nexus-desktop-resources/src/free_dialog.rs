//! The "Free disk" confirmation (board D2) and its run. It asks once, lists what goes and what stays, and then runs
//! each step in turn. A step the host refuses, such as a worktree that gained changes meanwhile, is skipped. Board
//! D3's line then says what happened, where the suggestions were.
//!
//! While it runs (design page "Resources: Free disk progress", boards F1–F4 and M1): the primary button widens to the
//! whole row over `UI_LONG` and becomes a progress bar that fills as space frees, its words in two inks. Each line
//! shows a turning arc while one of its steps runs, then a check. At the end the bar says "Done", holds for `SLOW`,
//! and the dialog fades out over `UI_EXIT`. Less motion keeps the states and drops the movement.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, Entity, FontWeight, Render, Transformation, Window, div,
    percentage, px, relative,
};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format::disk_size;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::free_plan::{LineKind, LineProgress, Plan, Step, StepState};
use crate::page::ResourcesPage;
use crate::page_motion;

/// How long "Stop and free disk…" waits, at most, for a stopped agent to let go of its worktree.
const STOP_WAIT: Duration = Duration::from_secs(10);
const STOP_POLL: Duration = Duration::from_millis(500);
/// The dialog's width and padding: its rows are the difference.
const DIALOG_WIDTH: f32 = 460.;
const DIALOG_PADDING: f32 = 24.;
const ROW_WIDTH: f32 = DIALOG_WIDTH - 2. * DIALOG_PADDING;
/// About the "Free 33.8 GB" button's width, where the progress bar starts to widen from.
const BAR_FROM: f32 = 120.;
/// One turn of a working line's arc (the composer's `ARC_TURN`).
const ARC_TURN: Duration = Duration::from_millis(1100);

/// The open dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Freeing {
    pub plan: Plan,
    /// Some while it runs: the bytes freed so far.
    pub freed: Option<u64>,
    /// Each step's state, in the plan's order.
    pub states: Vec<StepState>,
    /// Every step ended: the bar says "Done" and holds.
    pub done: bool,
    /// The hold ended: the dialog fades out.
    pub closing: bool,
    /// The working lines' arc: one view, so only it redraws as it turns.
    pub arc: Option<Entity<TurningArc>>,
}

/// What the last run did, for board D3's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Freed {
    pub bytes: u64,
    pub skipped: usize,
}

impl ResourcesPage {
    /// Ask before running `plan`. An empty plan asks nothing.
    pub(crate) fn ask_to_free(&mut self, plan: Plan, cx: &mut Context<Self>) {
        if plan.is_empty() || self.freeing.as_ref().is_some_and(|freeing| freeing.freed.is_some()) {
            return;
        }
        let states = vec![StepState::Pending; plan.steps.len()];
        self.freeing = Some(Freeing {
            plan,
            freed: None,
            states,
            done: false,
            closing: false,
            arc: None,
        });
        self.sessions_ui.menu = None;
        self.disk_ui.menu = None;
        cx.notify();
    }

    /// Cancel or Esc: only before it runs.
    pub(crate) fn cancel_free(&mut self, cx: &mut Context<Self>) {
        if self.freeing.as_ref().is_some_and(|freeing| freeing.freed.is_none()) {
            self.freeing = None;
            cx.notify();
        }
    }

    /// Mark step `at`, and the bytes freed so far.
    fn set_step(&mut self, at: usize, state: StepState, freed: u64, cx: &mut Context<Self>) {
        if let Some(freeing) = &mut self.freeing {
            if let Some(slot) = freeing.states.get_mut(at) {
                *slot = state;
            }
            freeing.freed = Some(freed);
        }
        cx.notify();
    }

    /// The primary button or Enter: run each step, then say what was freed.
    pub(crate) fn run_free(&mut self, cx: &mut Context<Self>) {
        let arc = cx.new(|_| TurningArc);
        let Some(freeing) = &mut self.freeing else { return };
        if freeing.freed.is_some() {
            return;
        }
        freeing.freed = Some(0);
        freeing.arc = Some(arc);
        let steps = freeing.plan.steps.clone();
        for step in &steps {
            if let Step::Remove { stop: Some(id), .. } = step {
                self.host.stop(id, cx);
            }
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut freed = Freed { bytes: 0, skipped: 0 };
            let mut removed = Vec::new();
            for (at, step) in steps.into_iter().enumerate() {
                let so_far = freed.bytes;
                let Ok(()) = this.update(cx, |this, cx| this.set_step(at, StepState::Running, so_far, cx)) else {
                    return;
                };
                let removed_before = removed.len();
                let done = match &step {
                    Step::Clear { path, .. } => {
                        let Ok(reply) = this.update(cx, |this, cx| this.host.clear_output(path.clone(), cx)) else {
                            return;
                        };
                        match reply.await {
                            Ok(Ok(bytes)) => {
                                crate::disk_scan::forget(path);
                                Some(bytes)
                            }
                            _ => None,
                        }
                    }
                    Step::Remove { listed, bytes, stop } => {
                        // A stopped agent lets go of its worktree a moment later: try again until it does.
                        let tries = if stop.is_some() {
                            STOP_WAIT.as_millis() / STOP_POLL.as_millis()
                        } else {
                            1
                        };
                        let mut done = false;
                        for attempt in 0..tries {
                            if attempt == 1 {
                                let Ok(()) =
                                    this.update(cx, |this, cx| this.set_step(at, StepState::Waiting, so_far, cx))
                                else {
                                    return;
                                };
                            }
                            if attempt > 0 {
                                cx.background_executor().timer(STOP_POLL).await;
                            }
                            let Ok(reply) = this.update(cx, |this, cx| this.host.remove_worktree(listed.clone(), cx))
                            else {
                                return;
                            };
                            if let Ok(Ok(())) = reply.await {
                                done = true;
                                break;
                            }
                        }
                        if done {
                            crate::disk_scan::forget(&listed.path);
                            removed.push(listed.path.clone());
                        }
                        done.then_some(*bytes)
                    }
                };
                let state = match done {
                    Some(bytes) => {
                        freed.bytes += bytes;
                        StepState::Done(bytes)
                    }
                    None => {
                        freed.skipped += 1;
                        StepState::Skipped
                    }
                };
                let so_far = freed.bytes;
                let gone: Vec<String> = removed[removed_before..].to_vec();
                let Ok(()) = this.update(cx, |this, cx| {
                    this.set_step(at, state, so_far, cx);
                    // A removed worktree leaves the list now, so the rows fade and fold one by one (board D3).
                    if !gone.is_empty() {
                        this.disk.update(cx, |disk, cx| disk.drop_rows(&gone, cx));
                    }
                }) else {
                    return;
                };
            }
            // Board F4: "Done" holds, then the dialog fades out.
            let Ok(still) = this.update(cx, |this, cx| {
                if let Some(freeing) = &mut this.freeing {
                    freeing.done = true;
                }
                cx.notify();
                cx.reduce_motion()
            }) else {
                return;
            };
            cx.background_executor().timer(motion::SLOW).await;
            if !still {
                let Ok(()) = this.update(cx, |this, cx| {
                    if let Some(freeing) = &mut this.freeing {
                        freeing.closing = true;
                    }
                    cx.notify();
                }) else {
                    return;
                };
                cx.background_executor().timer(motion::UI_EXIT).await;
            }
            this.update(cx, |this, cx| {
                this.disk.update(cx, |disk, cx| disk.drop_rows(&removed, cx));
                this.freeing = None;
                this.freed = Some(freed);
                this.rescan(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The dialog over the page, when one is open.
    pub(crate) fn render_free_dialog(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let freeing = self.freeing.as_ref()?;
        let plan = &freeing.plan;
        let running = freeing.freed.is_some();
        let still = cx.reduce_motion();
        let dialog = v_flex()
            .id("resources-free-dialog")
            .debug_selector(|| "resources-free-dialog".into())
            .occlude()
            .w(px(DIALOG_WIDTH))
            .p(px(DIALOG_PADDING))
            .gap(px(12.))
            .rounded(px(12.))
            .bg(palette.pop)
            .border_1()
            .border_color(palette.border)
            .child(
                div()
                    .debug_selector(|| "resources-free-title".into())
                    .text_size(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child(plan.title(freeing.freed, freeing.done)),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(palette.muted)
                    .child(plan.promise()),
            )
            .child(
                v_flex()
                    .py(px(4.))
                    .border_t_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .children(
                        plan.lines
                            .iter()
                            .enumerate()
                            .map(|(at, line)| render_line(at, line, freeing, palette)),
                    )
                    .when_some(plan.kept.clone(), |list, kept| {
                        list.child(
                            h_flex()
                                .py(px(8.))
                                .gap(px(10.))
                                .text_size(px(12.5))
                                .text_color(palette.muted)
                                .child(glyph(Lucide::Lock, palette.icon))
                                .child(kept),
                        )
                    }),
            )
            .child(if running {
                progress_bar(freeing, still, palette)
            } else {
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        dialog_button("resources-free-cancel", "Cancel".into(), false, palette)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_free(cx))),
                    )
                    .child(
                        dialog_button("resources-free-confirm", plan.button(), true, palette)
                            .on_click(cx.listener(|this, _, _, cx| this.run_free(cx))),
                    )
                    .into_any_element()
            });
        let scrim = div()
            .id("resources-free-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.background.opacity(0.6))
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| this.cancel_free(cx)))
            .child(dialog.on_click(|_, _, cx| cx.stop_propagation()));
        Some(if freeing.closing && !still {
            scrim
                .with_animation(
                    "resources-free-close",
                    Animation::new(motion::UI_EXIT).with_easing(motion::ease_out),
                    |scrim, t| scrim.opacity(1. - t),
                )
                .into_any_element()
        } else {
            scrim.into_any_element()
        })
    }
}

/// One line of the list: before it runs, the line as asked; then its own progress (boards F1–F4).
fn render_line(
    at: usize,
    line: &crate::free_plan::Line,
    freeing: &Freeing,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let progress = if freeing.freed.is_some() {
        freeing.plan.line_progress(line, &freeing.states)
    } else {
        LineProgress::Pending
    };
    let (mark, text_color, sub, bytes, state): (AnyElement, _, Option<String>, u64, &'static str) = match &progress {
        LineProgress::Pending => (
            glyph(line_icon(line.kind), palette.icon).into_any_element(),
            None,
            line.sub.map(str::to_string),
            line.bytes,
            "pending",
        ),
        LineProgress::Working(sub) => (
            match &freeing.arc {
                Some(arc) => div().size(px(14.)).child(arc.clone()).into_any_element(),
                None => glyph(line_icon(line.kind), palette.icon).into_any_element(),
            },
            None,
            Some(sub.clone()),
            line.bytes,
            "working",
        ),
        LineProgress::Done { sub, bytes } => (
            glyph(Lucide::Check, palette.strong).into_any_element(),
            Some(palette.muted),
            Some(sub.clone()),
            *bytes,
            "done",
        ),
        LineProgress::Skipped(sub) => (
            glyph(Lucide::Minus, palette.icon).into_any_element(),
            Some(palette.faint),
            Some(sub.clone()),
            line.bytes,
            "skipped",
        ),
    };
    h_flex()
        .id(("resources-free-line", at))
        .debug_selector(move || format!("resources-free-line-{at}-{state}"))
        .items_start()
        .py(px(8.))
        .gap(px(10.))
        .text_size(px(13.))
        .when_some(text_color, |row, color| row.text_color(color))
        // The mark sits on the first line of text: 14 px in an 18 px line.
        .child(div().flex_none().h(px(18.)).flex().items_center().child(mark))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(line.text.clone())
                .when_some(sub, |text, sub| {
                    text.child(div().text_size(px(12.)).text_color(palette.faint).truncate().child(sub))
                }),
        )
        .child(div().text_size(px(12.5)).child(disk_size(bytes)))
}

/// The progress bar the primary button becomes (board F1): it widens from the button to the whole row, its fill
/// eases to the share freed, and its words are drawn twice, in text ink on the track and in the button's ink on the
/// fill, so they read where the fill passes under them.
fn progress_bar(freeing: &Freeing, still: bool, palette: Palette) -> AnyElement {
    let plan = &freeing.plan;
    let freed = freeing.freed.unwrap_or(0);
    let share = plan.share(freed, freeing.done);
    let words = plan.progress_label(freed, freeing.done);
    let centered = |ink| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .h_full()
            .w(px(ROW_WIDTH))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .child(words.clone())
    };
    let fill = |ink| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .rounded_full()
            .overflow_hidden()
            .bg(palette.primary)
            .child(centered(ink))
    };
    let bar = div()
        .id("resources-free-progress")
        .debug_selector(|| "resources-free-progress".into())
        .relative()
        .h(px(30.))
        .rounded_full()
        .overflow_hidden()
        .bg(palette.primary.opacity(0.1))
        .child(centered(palette.foreground))
        .child(page_motion::share_width(
            "resources-free-fill",
            share,
            fill(palette.primary_foreground),
        ))
        // On press the button's own fill drains as the bar widens, so the white pill turns into the bar.
        .when(!still, |bar| {
            bar.child(fill(palette.primary_foreground).h_full().with_animation(
                "resources-free-drain",
                Animation::new(motion::UI_LONG).with_easing(motion::ease_out),
                |fill, t| fill.w(relative(1. - t)),
            ))
        });
    let bar = if still {
        bar.w(px(ROW_WIDTH)).into_any_element()
    } else {
        bar.with_animation(
            "resources-free-open",
            Animation::new(motion::UI_LONG).with_easing(motion::ease_out),
            |bar, t| bar.w(px(BAR_FROM + (ROW_WIDTH - BAR_FROM) * t)),
        )
        .into_any_element()
    };
    h_flex().w_full().justify_end().child(bar).into_any_element()
}

/// A working line's mark: a 14 px arc turning once in `ARC_TURN`, a view of its own so only it redraws. Under less
/// motion it stands still.
pub struct TurningArc;

impl Render for TurningArc {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = nexus_desktop_ui::palette::current(cx);
        let arc = Icon::new(Lucide::LoaderCircle).size(px(14.)).text_color(palette.strong);
        if cx.reduce_motion() {
            return arc.into_any_element();
        }
        arc.with_animation(
            "resources-free-arc",
            Animation::new(ARC_TURN).repeat().with_max_fps(motion::LOOP_FPS),
            |icon, turn| icon.transform(Transformation::rotate(percentage(turn))),
        )
        .into_any_element()
    }
}

pub(crate) fn line_icon(kind: LineKind) -> Lucide {
    match kind {
        LineKind::Clear => Lucide::BrushCleaning,
        LineKind::Archived => Lucide::Archive,
        LineKind::Orphans => Lucide::Folder,
        LineKind::Remove => Lucide::Trash,
    }
}

/// The dialog's buttons: the primary is filled, Cancel is quiet.
fn dialog_button(
    id: &'static str,
    label: String,
    primary: bool,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(30.))
        .px(px(14.))
        .rounded_full()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(primary, |button| {
            button.bg(palette.primary).text_color(palette.primary_foreground)
        })
        .when(!primary, |button| {
            button.text_color(palette.muted).hover(|style| style.bg(palette.hover))
        })
        .child(label)
}
