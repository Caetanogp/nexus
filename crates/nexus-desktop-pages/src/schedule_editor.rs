//! A bot schedule's editor: Hourly, On days, Monthly or Cron, the time zone, and under them the schedule in plain words
//! with its next three runs, or the one thing to fix. Every mode saves one cron line
//! ([`nexus_desktop_models::bot_schedule`]); a schedule above the bot's runs an hour can't be saved. New bot's trigger
//! form and the bot's Overview both show it, and read [`ScheduleEditor::draft`] when they save.

use chrono::NaiveDateTime;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bot_cron::CronPart;
use nexus_desktop_models::bot_schedule::{EVERY, Mode, RUNS_PER_HOUR, ScheduleDraft, reading};

use crate::bot_new::field_frame as framed;
use crate::palette::Palette;
use crate::{palette, ui};

/// The day chips, Sunday first as the draft keeps them.
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The time zones a schedule offers: this computer's, UTC, and the schedule's own when it is another. Without a
/// time-zone database here, only these show their next runs before the schedule is saved.
pub fn zone_choices(local: &str, current: &str) -> Vec<String> {
    let mut zones = vec![local.to_string()];
    for zone in ["UTC", current] {
        if !zone.is_empty() && !zones.iter().any(|known| known == zone) {
            zones.push(zone.to_string());
        }
    }
    zones
}

/// The wall clock in `zone`, when this computer knows it: its own zone, or UTC.
fn now_in(zone: &str, local: &str) -> Option<NaiveDateTime> {
    if zone == "UTC" {
        Some(chrono::Utc::now().naive_utc())
    } else if zone == local {
        Some(chrono::Local::now().naive_local())
    } else {
        None
    }
}

pub struct ScheduleEditor {
    draft: ScheduleDraft,
    /// This computer's time zone (IANA).
    local: String,
    /// The bot's runs an hour: a schedule above it can't be saved.
    cap: usize,
    at: Entity<InputState>,
    cron: Entity<InputState>,
    day: Entity<InputState>,
    _typing: Vec<Subscription>,
}

impl ScheduleEditor {
    /// A new schedule in this computer's zone, `local`.
    pub fn new(local: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let (at, cron, day) = (
            input("09:00", window, cx),
            input("0 9 * * 1-5", window, cx),
            input("1", window, cx),
        );
        // The reading follows what is typed.
        let typing = [&at, &cron, &day]
            .map(|input| {
                cx.subscribe(input, |_: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .into();
        let mut editor = Self {
            draft: ScheduleDraft::new(local),
            local: local.to_string(),
            cap: RUNS_PER_HOUR,
            at,
            cron,
            day,
            _typing: typing,
        };
        editor.set(ScheduleDraft::new(local), window, cx);
        editor
    }

    /// The bot's own runs an hour, when it is not the default.
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
    }

    /// The schedule as the fields hold it now.
    pub fn draft(&self, cx: &App) -> ScheduleDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut draft = self.draft.clone();
        draft.at = text(&self.at);
        draft.cron = text(&self.cron);
        draft.day_of_month = text(&self.day).trim().parse().unwrap_or(0);
        draft
    }

    /// Show `draft`, its text fields included.
    pub fn set(&mut self, draft: ScheduleDraft, window: &mut Window, cx: &mut Context<Self>) {
        let set = |input: &Entity<InputState>, text: String, window: &mut Window, cx: &mut Context<Self>| {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        set(&self.at, draft.at.clone(), window, cx);
        set(&self.cron, draft.cron.clone(), window, cx);
        set(&self.day, draft.day_of_month.to_string(), window, cx);
        self.draft = draft;
        cx.notify();
    }

    fn switch_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let mut draft = self.draft(cx);
        draft.switch(mode);
        self.set(draft, window, cx);
    }

    fn render_body(
        &self,
        draft: &ScheduleDraft,
        wrong: Option<CronPart>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = |input: &Entity<InputState>| framed(ui::input_box(input, palette), palette);
        match draft.mode {
            Mode::Hourly => ui::field(
                "Every",
                h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(EVERY.into_iter().map(|(every, label)| {
                        ui::chip(
                            SharedString::from(format!("schedule-every-{every}")),
                            label,
                            every == draft.every,
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.draft.every = every;
                            cx.notify();
                        }))
                    })),
                palette,
            ),
            Mode::OnDays => h_flex()
                .items_start()
                .gap(px(14.))
                .child(ui::field(
                    "Days",
                    h_flex()
                        .gap(px(4.))
                        .children(DAYS.into_iter().enumerate().map(|(at, day)| {
                            ui::chip(
                                SharedString::from(format!("schedule-day-{at}")),
                                day,
                                draft.days[at],
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.draft.days[at] = !this.draft.days[at];
                                cx.notify();
                            }))
                        })),
                    palette,
                ))
                .child(ui::field("At", input(&self.at).w(px(80.)), palette)),
            Mode::Monthly => h_flex()
                .gap(px(14.))
                .child(ui::field("Day of the month", input(&self.day).w(px(80.)), palette))
                .child(ui::field("At", input(&self.at).w(px(80.)), palette)),
            Mode::Cron => v_flex()
                .gap(px(4.))
                .child(ui::label("Cron line", palette))
                .child(input(&self.cron).font_family(ui::MONO))
                .child(cron_parts(wrong, palette)),
        }
    }

    fn render_zone(&self, draft: &ScheduleDraft, palette: Palette, cx: &mut Context<Self>) -> Div {
        let zones = zone_choices(&self.local, &draft.timezone);
        let chips = zones.into_iter().enumerate().map(|(at, zone)| {
            let label = if zone == self.local {
                format!("{zone} (this computer)")
            } else {
                zone.clone()
            };
            ui::chip(
                SharedString::from(format!("schedule-zone-{at}")),
                label,
                zone == draft.timezone,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.draft.timezone = zone.clone();
                cx.notify();
            }))
        });
        ui::field("Time zone", h_flex().flex_wrap().gap(px(6.)).children(chips), palette)
    }
}

impl Render for ScheduleEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let draft = self.draft(cx);
        let modes = ui::tabs(palette).children(Mode::ALL.into_iter().map(|mode| {
            ui::tab(
                SharedString::from(format!("schedule-mode-{}", mode.label())),
                mode.label(),
                mode == draft.mode,
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.switch_mode(mode, window, cx)))
        }));
        let checked = draft.check(self.cap);
        let wrong = checked.as_ref().err().and_then(|error| error.part());
        let said = match &checked {
            Ok(cron) => {
                let read = reading(cron, now_in(&draft.timezone, &self.local));
                let next = if read.next.is_empty() {
                    "The next runs show here for this computer's zone or UTC.".to_string()
                } else {
                    read.next
                };
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(read.title),
                    )
                    .child(ui::footnote(next, palette))
            }
            Err(error) => v_flex().child(ui::error_line(error.line(), palette)),
        };
        v_flex()
            .gap(px(10.))
            .child(h_flex().child(modes))
            .child(self.render_body(&draft, wrong, palette, cx))
            .child(self.render_zone(&draft, palette, cx))
            .child(said)
    }
}

/// The five parts of a cron line, under its field, the one to fix in red.
fn cron_parts(wrong: Option<CronPart>, palette: Palette) -> Div {
    h_flex().gap(px(10.)).children(CronPart::ALL.into_iter().map(|part| {
        div()
            .text_size(px(11.5))
            .font_family(ui::MONO)
            .text_color(if wrong == Some(part) {
                palette.destructive
            } else {
                palette.faint
            })
            .child(part.label())
    }))
}

#[cfg(test)]
#[path = "schedule_editor_tests.rs"]
mod tests;
