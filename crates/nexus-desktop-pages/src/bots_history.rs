//! The bot page's History (design "Bot History tab", boards H1–H6): every time the bot woke, newest first, 20 to a
//! page. A row says how the run stands, when it was queued, what woke it, what came of it, how long it took and what it
//! cost. A click opens its details in place, over `motion::COLLAPSE` (`motion::reveal`); several may be open, and a
//! page change closes them. Under the list, the range shown and Newer and Older.
//!
//! The bots model reads and pages the runs ([`Bots::history`], `bots_history.rs` in the models crate); the words come
//! from [`bot_runs`]. This view holds the model's [`HistoryWatch`], so page 1 follows new runs only while History
//! shows. A run that comes in at the top slides in (`motion::reveal`); under less motion it is just there.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_desktop_models::bot_runs::{self, History, Mark, Reading, Tone, WokeIcon};
use nexus_desktop_models::bot_trigger_edit::Known;
use nexus_desktop_models::bot_trigger_rows;
use nexus_desktop_models::bots::history::HistoryWatch;
use nexus_desktop_models::bots::{Bots, BotsEvent};
use nexus_desktop_ui::motion;
use nexus_desktop_ui::tooltip::Tip as _;

use crate::palette::Palette;
use crate::{palette, ui};

/// Opens a cloud session by its id: a run's session from its details.
pub type OpenSession = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The list's column, as the design's.
const COLUMN: f32 = 860.;
const ROW: f32 = 36.;
const HEADS: f32 = 28.;
const GAP: f32 = 12.;
const MARK: f32 = 20.;
const WHEN: f32 = 150.;
const WOKE: f32 = 230.;
const TOOK: f32 = 64.;
const COST: f32 = 56.;
/// Where the details' text starts: under the When column.
const DETAILS_INSET: f32 = 12. + MARK + GAP;
/// Rows the skeleton shows while the first page loads.
const SKELETON_ROWS: usize = 8;

/// One bot's History tab.
pub struct BotHistory {
    bots: Entity<Bots>,
    id: String,
    open_session: Option<OpenSession>,
    /// The rows whose details show.
    open: HashSet<String>,
    /// The page drawn last: a change closes the details.
    page: usize,
    /// Page 1's runs at the last read, to tell which just came in.
    seen: Vec<String>,
    /// Runs that came in on top: drawn closed for one frame, then they slide open.
    entering: HashSet<String>,
    /// A spinning arc for each running run, each its own view so its frames redraw only the arc.
    arcs: HashMap<String, Entity<RunArc>>,
    _watch: HistoryWatch,
    _sub: Subscription,
}

impl BotHistory {
    pub fn new(bots: Entity<Bots>, id: String, open_session: Option<OpenSession>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&bots, |this: &mut Self, _, event: &BotsEvent, cx| match event {
            BotsEvent::History(id) if *id == this.id => {
                this.sync(cx);
                cx.notify();
            }
            BotsEvent::Triggers(id) if *id == this.id => cx.notify(),
            BotsEvent::Listed | BotsEvent::Reset => cx.notify(),
            _ => {}
        });
        let watch = bots.update(cx, |bots, cx| {
            // The triggers name what woke a scheduled run.
            bots.load_triggers(&id, cx);
            bots.watch_history(&id, cx)
        });
        let mut this = Self {
            bots,
            id,
            open_session,
            open: HashSet::new(),
            page: 0,
            seen: Vec::new(),
            entering: HashSet::new(),
            arcs: HashMap::new(),
            _watch: watch,
            _sub: sub,
        };
        this.sync(cx);
        this
    }

    /// Follow what the model read: close the details on a page change, note the runs that came in, and keep an arc
    /// for each running run.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(history) = self.bots.read(cx).history(&self.id) else {
            return;
        };
        let page = history.page();
        let live = history.live();
        let shown: Vec<String> = history.shown().iter().map(|card| card.run.id.clone()).collect();
        let arrived: Vec<String> = bot_runs::arrivals(&self.seen, history.shown())
            .into_iter()
            .map(String::from)
            .collect();
        let running: Vec<String> = history
            .shown()
            .iter()
            .filter(|card| bot_runs::mark(card.run.status).0 == Mark::Running)
            .map(|card| card.run.id.clone())
            .collect();
        if page != self.page {
            self.page = page;
            self.open.clear();
            self.entering.clear();
        }
        self.entering.extend(arrived);
        self.seen = if live { shown } else { Vec::new() };
        self.arcs.retain(|id, _| running.contains(id));
        for id in running {
            self.arcs.entry(id).or_insert_with(|| cx.new(|_| RunArc));
        }
    }

    fn toggle(&mut self, run: &str, cx: &mut Context<Self>) {
        if !self.open.remove(run) {
            self.open.insert(run.to_string());
        }
        cx.notify();
    }

    fn older(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.history_older(&id, cx));
    }

    fn newer(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.history_newer(&id, cx));
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.read_history_head(&id, cx));
    }

    fn render_list(
        &self,
        history: &History,
        triggers: &HashMap<String, String>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = chrono::Local::now();
        let now_ms = now.timestamp_millis();
        let live = history.live();
        let rows = history.shown().iter().map(|card| {
            let trigger = card
                .run
                .trigger_id
                .as_ref()
                .and_then(|id| triggers.get(id))
                .map(String::as_str);
            let row = self.render_run(card, trigger, &now, now_ms, palette, cx);
            if !live {
                return row;
            }
            let id = SharedString::from(format!("bot-run-in-{}", card.run.id));
            motion::reveal(id, !self.entering.contains(&card.run.id), Some(row)).into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        v_flex().child(column_heads(palette)).children(rows)
    }

    fn render_run(
        &self,
        card: &RunCard,
        trigger: Option<&str>,
        now: &chrono::DateTime<chrono::Local>,
        now_ms: i64,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run = &card.run;
        let open = self.open.contains(&run.id);
        let (mark, mark_name) = bot_runs::mark(run.status);
        let woke = bot_runs::woke_by(card, trigger);
        let outcome = bot_runs::outcome(card);
        let exact = bot_runs::exact(&run.queued_at);
        let key = run.id.clone();
        let line = h_flex()
            .id(SharedString::from(format!("bot-run-{}", run.id)))
            .debug_selector(|| "bot-history-row".into())
            .h(px(ROW))
            .px(px(12.))
            .gap(px(GAP))
            .rounded(px(nexus_desktop_ui::tokens::ROW_RADIUS))
            .when(open, |row| row.rounded_b(px(0.)).bg(palette.hover))
            .hover(|style| style.bg(palette.hover))
            .cursor_pointer()
            .text_size(px(13.))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&key, cx)))
            .child(
                div()
                    .id(SharedString::from(format!("bot-run-mark-{}", run.id)))
                    .w(px(MARK))
                    .flex_none()
                    .tip_status(mark_name)
                    .child(self.mark(mark, &run.id, palette)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("bot-run-when-{}", run.id)))
                    .w(px(WHEN))
                    .flex_none()
                    .truncate()
                    .text_color(palette.muted)
                    .tip_full_with(exact.clone(), move |window, cx| {
                        Tooltip::new(exact.clone()).build(window, cx)
                    })
                    .child(bot_runs::when(&run.queued_at, now)),
            )
            .child(
                h_flex()
                    .w(px(WOKE))
                    .flex_none()
                    .gap(px(8.))
                    .text_color(palette.muted)
                    .child(ui::icon(woke_icon(woke.icon), palette.icon).size(px(14.)).flex_none())
                    .child(div().min_w_0().truncate().child(woke.short)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(tone_color(outcome.tone, palette))
                    .when(outcome.tone == Tone::Strong, |cell| {
                        cell.font_weight(FontWeight::MEDIUM)
                    })
                    .child(outcome.text),
            )
            .child(number(bot_runs::took(card, now_ms), TOOK, palette))
            .child(number(bot_runs::cost(run.spend_micros), COST, palette));
        let details_id = SharedString::from(format!("bot-run-details-{}", run.id));
        let details = open.then(|| self.render_details(card, &woke.full, palette).into_any_element());
        v_flex()
            .child(line)
            .child(motion::reveal(details_id, open, details))
            .into_any_element()
    }

    /// The mark at the start of a row. Only a failed run takes a hue.
    fn mark(&self, mark: Mark, run: &str, palette: Palette) -> AnyElement {
        let (name, color) = match mark {
            Mark::Running => {
                if let Some(arc) = self.arcs.get(run) {
                    return arc.clone().into_any_element();
                }
                (Lucide::LoaderCircle, palette.foreground)
            }
            Mark::Done => (Lucide::Check, palette.faint),
            Mark::Failed => (Lucide::X, palette.destructive),
            Mark::Queued => (Lucide::CircleDashed, palette.muted),
            Mark::NeedsYou => (Lucide::CircleAlert, palette.strong),
            Mark::Cancelled => (Lucide::Ban, palette.faint),
            Mark::Expired => (Lucide::Clock, palette.faint),
        };
        ui::icon(name, color).size(px(16.)).into_any_element()
    }

    fn render_details(&self, card: &RunCard, woke: &str, palette: Palette) -> Div {
        let outcome = bot_runs::outcome(card);
        let woke_line = h_flex()
            .gap(px(8.))
            .flex_wrap()
            .child(div().text_color(palette.foreground).child(woke.to_string()))
            .when(card.run.read_only, |line| line.child(ui::pill("Read-only", palette)));
        let sessions = (!card.sessions.is_empty()).then(|| {
            let rows = card.sessions.iter().enumerate().map(|(at, session)| {
                let open = self.open_session.clone().map(|open| {
                    let id = session.id.clone();
                    ui::button(
                        SharedString::from(format!("bot-run-open-{}", session.id)),
                        "Open",
                        palette,
                    )
                    .h(px(24.))
                    .on_click(move |_, window, cx| open(id.clone(), window, cx))
                });
                h_flex()
                    .h(px(28.))
                    .gap(px(8.))
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(palette.faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(palette.foreground)
                            .child(bot_runs::session_label(&card.sessions, at)),
                    )
                    .children(open)
            });
            detail_line("Sessions", v_flex().flex_1().gap(px(4.)).children(rows), palette)
        });
        v_flex()
            .debug_selector(|| "bot-history-details".into())
            .bg(palette.hover)
            .rounded_b(px(nexus_desktop_ui::tokens::ROW_RADIUS))
            .pl(px(DETAILS_INSET))
            .pr(px(12.))
            .pt(px(4.))
            .pb(px(12.))
            .mb(px(4.))
            .gap(px(8.))
            .text_size(px(13.))
            .child(detail_line("Woke by", woke_line, palette))
            .child(detail_line(
                if outcome.why { "Why" } else { "Outcome" },
                div().text_color(tone_color(outcome.tone, palette)).child(outcome.text),
                palette,
            ))
            .children(sessions)
            .child(div().text_color(palette.faint).child(bot_runs::meta(card)))
    }

    fn render_pager(&self, history: &History, palette: Palette, cx: &mut Context<Self>) -> Div {
        let page_button = |id: &'static str, label: &'static str, on: bool| {
            let button = if on {
                ui::button(id, label, palette)
            } else {
                ui::disabled_button(id, label, palette)
            };
            button.debug_selector(move || id.into())
        };
        let newer = page_button("bot-history-newer", "Newer", history.can_newer())
            .when(history.can_newer(), |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.newer(cx)))
            });
        let loading = *history.reading() == Reading::Loading;
        let older = page_button("bot-history-older", "Older", history.can_older() && !loading)
            .when(history.can_older() && !loading, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.older(cx)))
            });
        let failed = match history.reading() {
            Reading::Failed(line) => Some(line.clone()),
            _ => None,
        };
        v_flex()
            .gap(px(8.))
            .child(
                h_flex()
                    .debug_selector(|| "bot-history-pager".into())
                    .gap(px(8.))
                    .px(px(12.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(palette.border)
                    .text_size(px(13.))
                    .when(history.capped(), |pager| {
                        pager.child(
                            div()
                                .text_color(palette.faint)
                                .child("Gateway sends the newest 100 runs; older ones aren't shown yet."),
                        )
                    })
                    .child(div().flex_1())
                    .children(
                        history
                            .range()
                            .map(|range| div().mr(px(4.)).text_color(palette.muted).child(range)),
                    )
                    .child(newer)
                    .child(older),
            )
            .children(failed.map(|line| {
                h_flex()
                    .px(px(12.))
                    .gap(px(8.))
                    .child(ui::error_line(line, palette))
                    .child(
                        ui::button("bot-history-older-retry", "Try again", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.older(cx))),
                    )
            }))
    }
}

impl Render for BotHistory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        if !self.entering.is_empty() {
            // Drawn closed this frame: open them on the next, so they slide in.
            cx.on_next_frame(window, |this, _, cx| {
                this.entering.clear();
                cx.notify();
            });
        }
        let bots = self.bots.read(cx);
        let name = bots.bot(&self.id).map(|bot| bot.name.clone()).unwrap_or_default();
        let triggers: HashMap<String, String> = bots
            .triggers(&self.id)
            .ready()
            .map(|triggers| {
                triggers
                    .iter()
                    .map(|trigger| (trigger.id.clone(), bot_trigger_rows::title(trigger, Known::default())))
                    .collect()
            })
            .unwrap_or_default();
        let history = bots.history(&self.id).cloned().unwrap_or_default();
        let body = if !history.read() {
            match history.reading() {
                Reading::Failed(line) => v_flex()
                    .debug_selector(|| "bot-history-failed".into())
                    .items_center()
                    .py(px(48.))
                    .gap(px(10.))
                    .child(ui::error_line(format!("The runs did not load: {line}"), palette))
                    .child(
                        ui::button("bot-history-retry", "Try again", palette)
                            .debug_selector(|| "bot-history-retry".into())
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                    .into_any_element(),
                _ => skeleton(palette).into_any_element(),
            }
        } else if history.shown().is_empty() {
            ui::empty(
                "No runs yet",
                format!("{name} wakes when a trigger fires, a message comes, or you press Run now."),
                palette,
            )
            .debug_selector(|| "bot-history-empty".into())
            .into_any_element()
        } else {
            v_flex()
                .gap(px(12.))
                .child(self.render_list(&history, &triggers, palette, cx))
                .child(self.render_pager(&history, palette, cx))
                .into_any_element()
        };
        div()
            .id("bot-history")
            .debug_selector(|| "bot-history".into())
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .pt(px(24.))
            .pb(px(32.))
            .child(v_flex().w_full().max_w(px(COLUMN)).mx_auto().child(body))
    }
}

/// The spinning arc of a running run: its own view, so its 30 frames a second redraw only the arc. Still under less
/// motion.
pub struct RunArc;

/// One turn of the arc.
const TURN: Duration = Duration::from_millis(1000);

impl Render for RunArc {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let arc = ui::icon(Lucide::LoaderCircle, palette(cx).foreground).size(px(16.));
        if cx.reduce_motion() {
            return arc.into_any_element();
        }
        arc.with_animation(
            "bot-run-arc",
            Animation::new(TURN).repeat().with_max_fps(motion::LOOP_FPS),
            |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
    }
}

fn woke_icon(icon: WokeIcon) -> Lucide {
    match icon {
        WokeIcon::Schedule => Lucide::Clock,
        WokeIcon::Github => Lucide::Github,
        WokeIcon::Chat => Lucide::MessageSquare,
        WokeIcon::Bot => Lucide::Bot,
        WokeIcon::RunNow => Lucide::Play,
        WokeIcon::Event => Lucide::Zap,
    }
}

fn tone_color(tone: Tone, palette: Palette) -> Hsla {
    match tone {
        Tone::Plain => palette.foreground,
        Tone::Faint => palette.faint,
        Tone::Strong => palette.strong,
        Tone::Error => palette.destructive,
    }
}

/// A number column, right-aligned.
fn number(text: String, width: f32, palette: Palette) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(palette.muted)
        .child(text)
}

fn column_heads(palette: Palette) -> Div {
    let head = |text: &'static str, width: Option<f32>, end: bool| {
        let cell = match width {
            Some(width) => div().w(px(width)).flex_none(),
            None => div().flex_1().min_w_0(),
        };
        cell.flex().when(end, |cell| cell.justify_end()).child(text)
    };
    h_flex()
        .h(px(HEADS))
        .px(px(12.))
        .gap(px(GAP))
        .text_size(px(12.))
        .text_color(palette.faint)
        .border_b_1()
        .border_color(palette.border)
        .child(div().w(px(MARK)).flex_none())
        .child(head("When", Some(WHEN), false))
        .child(head("Woke by", Some(WOKE), false))
        .child(head("Outcome", None, false))
        .child(head("Took", Some(TOOK), true))
        .child(head("Cost", Some(COST), true))
}

/// A label and its value, in the details.
fn detail_line(label: &'static str, value: impl IntoElement, palette: Palette) -> Div {
    h_flex()
        .items_start()
        .gap(px(GAP))
        .child(div().w(px(76.)).flex_none().text_color(palette.faint).child(label))
        .child(div().flex_1().min_w_0().child(value))
}

/// Rows of bars in the list's columns while the first page loads. They stand still.
fn skeleton(palette: Palette) -> Div {
    let bar = |width: f32| div().h(px(10.)).w(px(width)).rounded_full().bg(palette.hover);
    v_flex()
        .debug_selector(|| "bot-history-loading".into())
        .child(column_heads(palette))
        .children((0..SKELETON_ROWS).map(|ix| {
            let wide = (ix % 3) as f32 * 40.;
            h_flex()
                .h(px(ROW))
                .px(px(12.))
                .gap(px(GAP))
                .child(
                    div()
                        .w(px(MARK))
                        .flex_none()
                        .child(div().size(px(14.)).rounded_full().bg(palette.hover)),
                )
                .child(div().w(px(WHEN)).flex_none().child(bar(96.)))
                .child(div().w(px(WOKE)).flex_none().child(bar(120. + wide)))
                .child(div().flex_1().min_w_0().child(bar(160. + wide)))
                .child(div().w(px(TOOK)).flex_none().flex().justify_end().child(bar(36.)))
                .child(div().w(px(COST)).flex_none().flex().justify_end().child(bar(36.)))
        }))
}

#[cfg(test)]
#[path = "bots/history_tests.rs"]
mod tests;
