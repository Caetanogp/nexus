//! Settings › Appearance › "Mark a found setting": how the setting a search result opens on shows where it is
//! (`nexus_desktop_ui::found_mark`, design `pag_eQbwFcurhIgw`). One choice per style, as Show replies lists its
//! choices, and a "› Fine-tune" link that opens three sliders, Draw (In for every style but Trace), Hold and Fade, as
//! Transparency's Fine-tune does. Each pick, and each slider let go, plays the mark once on this row. Kept in
//! `settings.json` (`foundSettingMark`), on this computer.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::{FoundSettingMark, Settings};
use nexus_desktop_ui::found_mark::{self, FoundMark, QUICK, Style, Timing};

use super::Workspace;
use super::settings_shell::RowStatus;
use crate::i18n::tr;
use crate::pages::ui;
use crate::palette::Palette;

/// The row's anchor: Search, its "Saved" tag and its failure line.
pub(super) const ANCHOR: &str = "found-setting";

/// The mark as saved in `settings`, each part not saved at its default.
pub(super) fn from_settings(settings: &Settings) -> FoundMark {
    let saved = settings.found_setting_mark.clone().unwrap_or_default();
    let (draw, hold, fade) = QUICK.ms();
    FoundMark {
        style: saved.style.as_deref().and_then(Style::parse).unwrap_or_default(),
        timing: Timing::from_ms(
            saved.draw_ms.unwrap_or(draw),
            saved.hold_ms.unwrap_or(hold),
            saved.fade_ms.unwrap_or(fade),
        ),
    }
}

/// The mark as `settings.json` keeps it.
pub(super) fn to_settings(mark: FoundMark) -> FoundSettingMark {
    let (draw, hold, fade) = mark.timing.ms();
    FoundSettingMark {
        style: Some(mark.style.key().to_string()),
        draw_ms: Some(draw),
        hold_ms: Some(hold),
        fade_ms: Some(fade),
    }
}

/// Reads the saved mark once, at start, before the first window draws.
pub(crate) fn start(cx: &mut App) {
    found_mark::set(from_settings(&crate::desktop_settings::load()), cx);
}

/// Fine-tune: open or not, and its sliders while it is.
#[derive(Default)]
pub(in crate::workspace) struct FoundTune {
    open: bool,
    sliders: Option<Sliders>,
}

struct Sliders {
    draw: Entity<SliderState>,
    hold: Entity<SliderState>,
    fade: Entity<SliderState>,
    _changed: [Subscription; 3],
}

impl Sliders {
    fn timing(&self, cx: &App) -> Timing {
        let ms = |state: &Entity<SliderState>| state.read(cx).value().start().round().max(0.) as u32;
        Timing::from_ms(ms(&self.draw), ms(&self.hold), ms(&self.fade))
    }
}

impl FoundTune {
    /// Keep `mark`, use it from the next arrival on, and play it on this row. Sliders that are open move to it.
    pub(in crate::workspace) fn choose(workspace: &mut Workspace, mark: FoundMark, cx: &mut Context<Workspace>) {
        let status = match crate::desktop_settings::update(|settings| {
            settings.found_setting_mark = Some(to_settings(mark));
            Ok(())
        }) {
            Ok((settings, ())) => {
                workspace.settings_saved(&settings);
                crate::desktop_settings::Changed::publish(&settings, cx);
                RowStatus::Saved(std::time::Instant::now())
            }
            Err(error) => RowStatus::Failed(format!("{} {error}", tr("Not changed.")).into()),
        };
        // Used until Nexus quits even when it could not be kept, as a slider's value is.
        found_mark::set(mark, cx);
        if workspace.settings.found_tune.open {
            Self::build(workspace, cx);
        }
        workspace.set_row_status(ANCHOR, status, cx);
        workspace.settings.shell.fields.replay(ANCHOR, cx);
        cx.notify();
    }

    fn toggle(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
        let tune = &mut workspace.settings.found_tune;
        tune.open = !tune.open;
        if tune.open {
            Self::build(workspace, cx);
        } else {
            tune.sliders = None;
        }
        cx.notify();
    }

    /// The sliders at the mark now.
    fn build(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
        let (draw, hold, fade) = found_mark::current(cx).timing.ms();
        let slider = |value: u32, (min, max, step): (u32, u32, u32), cx: &mut Context<Workspace>| {
            cx.new(|_| {
                SliderState::new()
                    .min(min as f32)
                    .max(max as f32)
                    .step(step as f32)
                    .default_value(value as f32)
            })
        };
        let draw = slider(draw, found_mark::DRAW_MS, cx);
        let hold = slider(hold, found_mark::HOLD_MS, cx);
        let fade = slider(fade, found_mark::FADE_MS, cx);
        let changed = [&draw, &hold, &fade].map(|state| {
            cx.subscribe(state, |workspace: &mut Workspace, _, event: &SliderEvent, cx| {
                Self::on_slider(workspace, event, cx)
            })
        });
        workspace.settings.found_tune.sliders = Some(Sliders {
            draw,
            hold,
            fade,
            _changed: changed,
        });
    }

    /// A slider moves: its value shows; let go, the timing is kept and plays.
    fn on_slider(workspace: &mut Workspace, event: &SliderEvent, cx: &mut Context<Workspace>) {
        let Some(sliders) = &workspace.settings.found_tune.sliders else {
            return;
        };
        match event {
            SliderEvent::Change(_) => cx.notify(),
            SliderEvent::Release(_) => {
                let timing = sliders.timing(cx);
                let mark = FoundMark {
                    timing,
                    ..found_mark::current(cx)
                };
                if mark != found_mark::current(cx) {
                    Self::choose(workspace, mark, cx);
                }
            }
        }
    }

    /// The setting: its name and line, each style with its line, then Fine-tune.
    pub(in crate::workspace) fn render(
        workspace: &Workspace,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement + use<> {
        let mark = found_mark::current(cx);
        let writable = crate::desktop_settings::writable();
        let reduce = crate::paths::reduce_motion() || crate::zoom::system_reduces_motion();
        let choices: Vec<_> = Style::ALL
            .into_iter()
            .map(|style| {
                let on = style == mark.style;
                h_flex()
                    .id(SharedString::from(format!("found-setting-{}", style.key())))
                    .items_start()
                    .gap(px(10.))
                    .py(px(4.))
                    .child(super::project_memory_menu::radio(on, palette).mt(px(2.)))
                    .child(
                        v_flex()
                            .min_w(px(0.))
                            .gap(px(1.))
                            .child(div().text_size(px(13.)).child(tr(style.label())))
                            .child(ui::note(tr(style.detail()), palette)),
                    )
                    .when(writable && !on, |row| {
                        row.cursor_pointer().on_click(cx.listener(move |workspace, _, _, cx| {
                            let mark = FoundMark {
                                style,
                                ..found_mark::current(cx)
                            };
                            Self::choose(workspace, mark, cx);
                        }))
                    })
            })
            .collect();
        let tune = &workspace.settings.found_tune;
        let timing = tune.sliders.as_ref().map(|s| s.timing(cx)).unwrap_or(mark.timing);
        v_flex()
            .pt(px(14.))
            .gap(px(6.))
            .child(
                h_flex()
                    .gap(px(16.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(div().text_size(px(13.)).child(tr("Mark a found setting")))
                            .child(ui::note(
                                tr("How a setting you pick in Search settings shows where it is, after the page moves to it."),
                                palette,
                            )),
                    )
                    .children(workspace.row_status_tag(ANCHOR, palette)),
            )
            .child(v_flex().children(choices))
            .when(!writable, |column| {
                column.child(ui::note(crate::desktop_settings::READ_ONLY, palette))
            })
            .when(reduce && mark.style != Style::Off, |column| {
                column.child(ui::note(
                    tr("Reduce motion is on, so the mark shows still for the hold, then goes."),
                    palette,
                ))
            })
            // Off has nothing to time.
            .when(mark.style != Style::Off, |column| {
                column.child(Self::render_tune(tune, mark.style, timing, reduce, writable, palette, cx))
            })
            .children(
                workspace
                    .row_failure(ANCHOR)
                    .map(|why| ui::error_line(why, palette).mt(px(6.))),
            )
    }

    /// The "› Fine-tune" link, and the sliders under it while it is open.
    fn render_tune(
        tune: &FoundTune,
        style: Style,
        timing: Timing,
        reduce: bool,
        writable: bool,
        palette: Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let name = timing.name();
        let link = ui::focusable(
            h_flex()
                .id("found-setting-fine-tune")
                .flex_none()
                .h(px(24.))
                .px(px(4.))
                .ml(px(-4.))
                .gap(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
                .child(
                    Icon::new(if tune.open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .size(px(12.))
                    .text_color(palette.icon),
                )
                .child(tr("Fine-tune"))
                .when(!tune.open && name != Some("Quick"), |link| {
                    link.child(
                        div()
                            .text_color(palette.faint)
                            .child(format!("\u{b7} {}", tr(name.unwrap_or("Custom")))),
                    )
                })
                .on_click(cx.listener(|workspace, _, _, cx| Self::toggle(workspace, cx))),
            palette,
        );
        v_flex()
            .gap(px(8.))
            .child(h_flex().child(link))
            .when_some(tune.sliders.as_ref(), |column, sliders| {
                column.child(panel(sliders, style, timing, reduce, writable, palette, cx))
            })
    }
}

/// The sliders, what they make, and a way back to the default.
fn panel(
    sliders: &Sliders,
    style: Style,
    timing: Timing,
    reduce: bool,
    writable: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Div {
    let (draw, hold, fade) = timing.ms();
    let ms = |value: u32| format!("{value} ms");
    let first = if style == Style::Trace { tr("Draw") } else { tr("In") };
    v_flex()
        .w_full()
        .max_w(px(560.))
        .gap(px(12.))
        .p(px(14.))
        .rounded(px(12.))
        .bg(palette.raised)
        // Under less motion nothing draws in or fades: only the hold still counts.
        .child(slider_row(first, ms(draw), &sliders.draw, reduce || !writable, palette))
        .child(slider_row(tr("Hold"), ms(hold), &sliders.hold, !writable, palette))
        .child(slider_row(
            tr("Fade"),
            ms(fade),
            &sliders.fade,
            reduce || !writable,
            palette,
        ))
        .child(
            h_flex()
                .gap(px(12.))
                .justify_between()
                .child(ui::note(summary(style, timing), palette))
                .when(writable && timing != QUICK, |row| {
                    row.child(ui::focusable(
                        div()
                            .id("found-setting-reset")
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(palette.muted)
                            .underline()
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette.foreground))
                            .child(tr("Reset to Quick"))
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                let mark = FoundMark {
                                    timing: QUICK,
                                    ..found_mark::current(cx)
                                };
                                FoundTune::choose(workspace, mark, cx);
                            })),
                        palette,
                    ))
                }),
        )
}

/// What the timing makes, in a line: Quick, Calm or Custom, then each step.
fn summary(style: Style, timing: Timing) -> SharedString {
    let (draw, hold, fade) = timing.ms();
    let line = if style == Style::Trace {
        tr("{name}: draws in {draw} ms, holds {hold} ms, fades over {fade} ms.")
    } else {
        tr("{name}: in {draw} ms, holds {hold} ms, fades over {fade} ms.")
    };
    line.replace("{name}", &tr(timing.name().unwrap_or("Custom")))
        .replace("{draw}", &draw.to_string())
        .replace("{hold}", &hold.to_string())
        .replace("{fade}", &fade.to_string())
        .into()
}

/// A slider with its name on the left and its value on the right, as Transparency's.
fn slider_row(
    name: SharedString,
    value: String,
    state: &Entity<SliderState>,
    disabled: bool,
    palette: Palette,
) -> impl IntoElement {
    h_flex()
        .gap(px(12.))
        .when(disabled, |row| row.opacity(0.4))
        .child(
            div()
                .w(px(96.))
                .flex_none()
                .text_size(px(13.))
                .text_color(palette.muted)
                .child(name.clone()),
        )
        .child(
            div().flex_1().min_w(px(0.)).child(
                Slider::new(state)
                    .horizontal()
                    .disabled(disabled)
                    .accessibility_label(name),
            ),
        )
        .child(
            div()
                .w(px(64.))
                .flex_none()
                .text_size(px(13.))
                .text_color(palette.strong)
                .child(value),
        )
}

#[cfg(test)]
mod tests {
    use super::{FoundMark, FoundSettingMark, QUICK, Settings, Style, Timing};
    use super::{from_settings, summary, to_settings};

    #[test]
    fn nothing_saved_is_the_quick_trace() {
        assert_eq!(from_settings(&Settings::default()), FoundMark::default());
    }

    #[test]
    fn a_saved_mark_reads_back_and_odd_values_keep_to_their_range() {
        let mark = FoundMark {
            style: Style::StepBack,
            timing: Timing::from_ms(600, 1200, 900),
        };
        let settings = Settings {
            found_setting_mark: Some(to_settings(mark)),
            ..Settings::default()
        };
        assert_eq!(from_settings(&settings), mark);
        let odd = Settings {
            found_setting_mark: Some(FoundSettingMark {
                style: Some("glow".into()),
                draw_ms: Some(5),
                hold_ms: None,
                fade_ms: Some(99_999),
            }),
            ..Settings::default()
        };
        let read = from_settings(&odd);
        assert_eq!(read.style, Style::Trace);
        assert_eq!(read.timing.ms(), (100, 600, 1500));
    }

    #[test]
    fn the_summary_names_the_speed_and_each_step() {
        assert_eq!(
            summary(Style::Trace, QUICK).as_ref(),
            "Quick: draws in 280 ms, holds 600 ms, fades over 600 ms."
        );
        assert_eq!(
            summary(Style::Fill, Timing::from_ms(400, 0, 300)).as_ref(),
            "Custom: in 400 ms, holds 0 ms, fades over 300 ms."
        );
    }
}
