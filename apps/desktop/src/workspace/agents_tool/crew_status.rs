//! The crew outside the Agents tab: the top bar's pill and the line under the conversation while the lead waits on
//! its sub-agents and subsessions.
use super::super::crew_line::mark_view;
use super::super::glyph;
use super::super::side_pane::Tool;
use super::crew_waiting::{
    Act, CrewLine, FOOT, HEAD, LineRow, LineState, PAD_BOTTOM, PAD_TOP, RISE, ROW, STAGGER, Stop, arrive_after, closed,
    ghost, keeps_line, key, line_rows, rows_height, stop_question,
};
use super::*;
use crate::code::{Mark, group_split, more_line};
use crate::motion::{self, RingArc, Tween, TweenExt as _};
use crate::palette::Palette;
use crate::ui::format::elapsed_clock;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;

/// What the top bar's pill shows. None unless the session's sub-agents run, or background commands that the agent
/// waits on: once they end, the Agents tab keeps them and the bar lets the pill go. A command that is only kept running,
/// such as a dev server, shows no pill.
#[derive(Debug, PartialEq)]
pub(super) struct Pill {
    /// "2 agents running", or "3 tasks" once all have ended.
    label: String,
    /// Something still works: a spinner in place of the agent icon.
    running: bool,
    /// An agent needs you: the ring's hue.
    ring: Option<Hsla>,
}

pub(super) fn pill(crew: &Crew) -> Option<Pill> {
    let counts = &crew.counts;
    let running = counts.agents_running + counts.shells_running > 0;
    running.then(|| Pill {
        label: crew_fold::pill_label(counts),
        running,
        ring: model::waiting_hue(crew),
    })
}

/// The pill's count alone, for a tight bar: what still runs while something does, else every task.
fn short_count(counts: &nexus_workbench::crew_fold::CrewCounts) -> u64 {
    match counts.agents_running + counts.shells_running {
        0 => counts.total,
        running => running,
    }
}

/// "Waiting on 2 sub-agents and 1 subsession, one needs you": live `agents` (the harness's own) and `sessions`
/// (subsessions), `needs` nodes that need the person.
pub(super) fn waiting_line(agents: usize, sessions: usize, needs: usize) -> String {
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let what = match (agents, sessions) {
        (0, sessions) => count(sessions, "subsession", "subsessions"),
        (agents, 0) => count(agents, "sub-agent", "sub-agents"),
        (agents, sessions) => format!(
            "{} and {}",
            count(agents, "sub-agent", "sub-agents"),
            count(sessions, "subsession", "subsessions")
        ),
    };
    let live = agents + sessions;
    let who = format!("Waiting on {what}");
    match needs {
        0 => who,
        1 if live == 1 => format!("{who}, it needs you"),
        1 => format!("{who}, one needs you"),
        n => format!("{who}, {n} need you"),
    }
}

/// Whether the line under the conversation says the lead waits on its crew (`crewWaits`): while sub-agents live, and
/// the lead's turn has ended or the approval on screen is one of theirs. It takes the working line's place then.
pub(super) fn crew_waits(crew: &Crew, working: bool, approval: bool) -> bool {
    crew.counts.agents_running > 0 && if approval { !crew.needs.is_empty() } else { !working }
}

impl Workspace {
    /// Whether the open session's line ticks for the crew: its clock shows while sub-agents live.
    pub(in crate::workspace) fn crew_clock_shown(&self) -> bool {
        self.crew().is_some_and(|crew| crew.counts.agents_running > 0)
    }

    /// The top bar pill's words ("7 tasks") and its count alone ("7"), while the session has a crew.
    pub(in crate::workspace) fn crew_pill_words(&self) -> Option<(String, String)> {
        let crew = self.crew()?;
        let pill = pill(crew)?;
        Some((pill.label, short_count(&crew.counts).to_string()))
    }

    /// The top bar's pill: a spinner and "2 agents running" while they work, gone once they are done, and a
    /// ring in the waiting agent's hue while one needs you. It opens the side pane on the Agents tab. A tight bar
    /// shows the count alone (`words` false); the tooltip says what it counts.
    pub(in crate::workspace) fn render_crew_pill(
        &self,
        words: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let crew = self.crew()?;
        let mut pill = pill(crew)?;
        let tip: SharedString = if words {
            crate::key_bindings::with_hint("Show them in the side pane", Tool::Agents.shortcut_id()).into()
        } else {
            let tip = crate::key_bindings::with_hint(
                &format!("{}: show them in the side pane", pill.label),
                Tool::Agents.shortcut_id(),
            );
            pill.label = short_count(&crew.counts).to_string();
            tip.into()
        };
        let icon = if pill.running {
            Icon::new(Lucide::LoaderCircle)
                .size(px(12.))
                .text_color(palette.foreground)
                .with_animation(
                    "crew-pill-spinner",
                    Animation::new(Duration::from_millis(800))
                        .repeat()
                        .with_max_fps(crate::motion::LOOP_FPS),
                    |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
                )
                .into_any_element()
        } else {
            glyph(Lucide::Bot, palette.icon).size(px(13.)).into_any_element()
        };
        Some(
            h_flex()
                .id("code-crew-pill")
                .flex_none()
                .mr(px(4.))
                .h(px(22.))
                .px(px(8.))
                .gap(px(6.))
                .rounded_full()
                .bg(palette.hover)
                .when_some(pill.ring, |pill, hue| pill.border(px(1.5)).border_color(hue))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if pill.running {
                    palette.foreground
                } else {
                    palette.muted
                })
                .cursor_pointer()
                .hover(|style| style.bg(palette.selected).text_color(palette.foreground))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.pick_tool(Tool::Agents, window, cx)))
                .child(icon)
                .child(pill.label)
                .into_any_element(),
        )
    }
}

impl Workspace {
    /// The line under the conversation while the lead waits on its sub-agents and subsessions: the crew ring, "Waiting
    /// on 3 sub-agents, one needs you" and the time since the earliest live one started; opened, the sub-agents under
    /// it. None when [`super::crew_status::crew_waits`] is not, once it has left.
    pub(in crate::workspace) fn render_crew_waiting(
        &self,
        working: bool,
        approval: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let View::Code(view) = &self.view else {
            return None;
        };
        let session = view.id.clone();
        let crew = self
            .crew()
            .filter(|crew| super::crew_status::crew_waits(crew, working, approval));
        let (agents, sessions) = crew.map_or((0, 0), model::live_split);
        let shown = crew.filter(|_| agents + sessions > 0);
        let words = shown.map(|crew| waiting_line(agents, sessions, crew.needs.len()));
        // The line leaves with a fade once its last agent ended; while the lead works again it gives way at once.
        let leaving_key = format!("crew-line-{session}");
        let phase = motion::presence_of_for(leaving_key, words.clone(), motion::UI_EXIT, cx)
            .filter(|_| !working || words.is_some());
        let entry = self.code_state.crew_lines.get(&session);
        let Some(crew) = shown else {
            return phase.map(|(_, words)| {
                motion::fade_out(
                    h_flex()
                        .h(px(HEAD))
                        .px(px(8.))
                        .gap(px(8.))
                        .text_sm()
                        .text_color(palette.muted)
                        .child(div().size(px(16.)).flex_none())
                        .child(words),
                    ElementId::Name(format!("crew-line-leaving-{session}").into()),
                )
                .into_any_element()
            });
        };
        let words = words.unwrap_or_default();
        // Until the crew sync or a click keeps its state, the line draws as a fresh one: closed.
        let line = entry.map(|entry| entry.state).unwrap_or_default();
        let caps = self
            .side
            .agents
            .as_ref()
            .and_then(|state| state.summary.as_ref())
            .and_then(|summary| summary.capabilities.as_deref());
        let rows = line_rows(crew, line.since, caps);
        let live = rows.iter().filter(|row| row.row.running()).count();
        let arcs: Vec<RingArc> = rows
            .iter()
            .map(|row| RingArc {
                key: row.key.clone(),
                mark: row.row.mark(),
            })
            .collect();
        let since = model::live_since(crew)
            .map(|since| elapsed_clock(Duration::from_millis((crate::code::now_ms() - since).max(0) as u64)));
        let head = self.render_crew_head(&session, &line, &words, since, &arcs, live, palette, cx);
        let open = line.open;
        let closing = !open
            && line
                .closed_at
                .is_some_and(|at| at.elapsed() < motion::UI_EXIT && !cx.reduce_motion());
        let (shown_rows, more) = group_split(rows.len());
        let body = (open || closing).then(|| self.render_crew_rows(&session, &line, &rows, more, palette, cx));
        let height = if open || closing { rows_height(shown_rows) } else { 0. };
        let fill = if open { 1. } else { 0. };
        let raised = palette.raised;
        let edge = palette.border;
        let focus_ring = palette.focus_ring();
        Some(
            v_flex()
                .id(SharedString::from(format!("crew-line-{session}")))
                .debug_selector(|| "crew-line".into())
                // Out 8 px each side, so the ring and the words line up with the transcript's text.
                .mx(px(-8.))
                .rounded(px(14.))
                .border_1()
                .when_some(entry, |card, entry| {
                    card.track_focus(&entry.focus)
                        .focus_visible(move |style| style.shadow(vec![focus_ring.clone()]))
                })
                .on_key_down(cx.listener({
                    let session = session.clone();
                    move |this, event: &KeyDownEvent, window, cx| {
                        if this.crew_line_key(&session, event.keystroke.key.as_str(), window, cx) {
                            cx.stop_propagation();
                        }
                    }
                }))
                .child(head)
                .child(div().w_full().overflow_hidden().children(body).with_tween(
                    ElementId::Name(format!("crew-line-height-{session}").into()),
                    height,
                    Tween::new(motion::COLLAPSE, motion::ease_out),
                    |rows, value| rows.h(px(value)),
                ))
                .with_tween(
                    ElementId::Name(format!("crew-line-fill-{session}").into()),
                    fill,
                    Tween::new(motion::COLLAPSE, motion::ease_out),
                    move |card, value| {
                        card.bg(raised.opacity(raised.a * value))
                            .border_color(edge.opacity(edge.a * value))
                    },
                )
                .into_any_element(),
        )
    }

    /// After each crew read: keep a line while the lead waits on live sub-agents, note when its words change, and drop
    /// it when it goes away, so the next one starts closed.
    pub(super) fn sync_crew_line(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let session = view.id.clone();
        let Some(crew) = self.crew() else {
            return;
        };
        if !keeps_line(crew) {
            self.code_state.crew_lines.remove(&session);
            return;
        }
        let (agents, sessions) = model::live_split(crew);
        let words = waiting_line(agents, sessions, crew.needs.len());
        match self.code_state.crew_lines.get_mut(&session) {
            Some(line) if line.words != words => {
                line.words = words;
                line.state.retitled = Some(Instant::now());
            }
            Some(_) => {}
            None => {
                let line = CrewLine::new(words, cx);
                self.code_state.crew_lines.insert(session, line);
            }
        }
    }

    /// Session `id`'s line, kept from now on if it was not yet.
    fn crew_line_mut(&mut self, id: &str, cx: &mut Context<Self>) -> Option<&mut CrewLine> {
        if !self.code_state.crew_lines.contains_key(id) {
            let crew = self.crew()?;
            let (agents, sessions) = model::live_split(crew);
            let words = waiting_line(agents, sessions, crew.needs.len());
            let line = CrewLine::new(words, cx);
            self.code_state.crew_lines.insert(id.to_string(), line);
        }
        self.code_state.crew_lines.get_mut(id)
    }

    /// The head: the ring, the words, the clock and the chevron; open, Stop all (or its question) at its end.
    #[allow(clippy::too_many_arguments)]
    fn render_crew_head(
        &self,
        session: &str,
        line: &LineState,
        words: &str,
        since: Option<String>,
        arcs: &[RingArc],
        live: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = line.open;
        let chevron = div()
            .flex_none()
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .child(glyph(Lucide::ChevronDown, palette.icon).size(px(14.)).with_tween(
                ElementId::Name(format!("crew-line-chevron-turn-{session}").into()),
                if open { 0.5 } else { 0. },
                Tween::new(motion::COLLAPSE, motion::ease_out),
                |icon, turn| icon.transform(Transformation::rotate(percentage(turn))),
            ));
        let chevron = motion::fade_to(
            chevron,
            ElementId::Name(format!("crew-line-chevron-{session}").into()),
            if open || line.hover { 1. } else { 0. },
        );
        let words_el = motion::retitle(
            div().min_w(px(0.)).truncate().child(words.to_string()),
            words,
            line.retitled,
        );
        let end = (open && live > 0).then(|| {
            if line.asking {
                let cancel = {
                    let session = session.to_string();
                    ghost("crew-line-cancel", "Cancel", palette).on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.crew_line_ask(&session, false, window, cx);
                    }))
                };
                let stop = {
                    let session = session.to_string();
                    ghost("crew-line-stop-yes", "Stop", palette)
                        .text_color(palette.destructive)
                        .border_1()
                        .border_color(palette.border)
                        .hover(|style| style.bg(palette.hover).text_color(palette.destructive))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.crew_line_stop_all(&session, window, cx);
                        }))
                };
                motion::arrive(
                    h_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(palette.foreground)
                                .child(stop_question(live)),
                        )
                        .child(cancel)
                        .child(stop),
                    ElementId::NamedInteger("crew-line-ask".into(), line.asked as u64),
                    RISE,
                )
                .into_any_element()
            } else {
                let session = session.to_string();
                ghost("crew-line-stop-all", "Stop all", palette)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.crew_line_ask(&session, true, window, cx);
                    }))
                    .into_any_element()
            }
        });
        let toggle = session.to_string();
        let hover = session.to_string();
        h_flex()
            .id("crew-line-head")
            .debug_selector(|| "crew-line-head".into())
            .relative()
            .w_full()
            .h(px(HEAD))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .text_sm()
            .text_color(palette.muted)
            .cursor_pointer()
            .when(!open, |head| {
                head.child(motion::hover_fill(
                    ElementId::Name(format!("crew-line-hover-{session}").into()),
                    palette.hover,
                    8.,
                ))
                .tooltip(|window, cx| Tooltip::new("Show sub-agents").build(window, cx))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let Some(line) = this.crew_line_mut(&hover, cx)
                    && line.state.hover != *hovered
                {
                    line.state.hover = *hovered;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.crew_line_toggle(&toggle, window, cx)))
            .child(motion::crew_ring(format!("crew-ring-{session}"), arcs, palette))
            .child(words_el)
            .children(since.map(|since| {
                div()
                    .flex_none()
                    .font_features(super::rows::tabular())
                    .text_color(palette.faint)
                    .child(format!("· {since}"))
            }))
            .child(chevron)
            .child(div().flex_1())
            .children(end)
            .into_any_element()
    }

    /// The rows under the head, then the foot.
    fn render_crew_rows(
        &self,
        session: &str,
        line: &LineState,
        rows: &[LineRow],
        more: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = crate::code::now_ms();
        let closing = !line.open;
        let body = rows
            .iter()
            .take(group_split(rows.len()).0)
            .enumerate()
            .map(|(ix, item)| {
                let row = &item.row;
                let live = row.running();
                let name = if row.title.is_empty() {
                    "Sub-agent".to_string()
                } else {
                    row.title.clone()
                };
                let cursor = line.cursor == Some(ix);
                let hovered = line.hover_row == Some(ix);
                let mark = motion::fade_in(
                    div().flex_none().size(px(16.)).child(mark_view(row.mark(), palette)),
                    ElementId::Name(format!("crew-line-mark-{}-{:?}", item.key, row.mark()).into()),
                );
                let now_line: AnyElement = if row.mark() == Mark::Running {
                    motion::shimmer(
                        format!("crew-line-now-{}", item.key),
                        row.now_line(),
                        palette.text_3(),
                        palette.foreground,
                    )
                    .into_any_element()
                } else {
                    div().child(row.now_line()).into_any_element()
                };
                let action: Option<AnyElement> = if row.mark() == Mark::Needs {
                    Some(
                        div()
                            .id(("crew-line-review", ix))
                            .flex_none()
                            .h(px(24.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .bg(palette.selected)
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.thumb))
                            .child("Review")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.answer_in_conversation(window, cx);
                            }))
                            .into_any_element(),
                    )
                } else if live && item.stop != Stop::No {
                    let tip = format!("Stop {name}");
                    let session = session.to_string();
                    let stop = item.stop.clone();
                    Some(
                        motion::fade_to(
                            div()
                                .id(("crew-line-stop", ix))
                                .flex_none()
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|style| style.bg(palette.selected))
                                .child(div().size(px(8.)).rounded(px(1.5)).bg(palette.text_2()))
                                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.crew_line_stop(&session, &stop, cx);
                                })),
                            ElementId::Name(format!("crew-line-stop-fade-{}", item.key).into()),
                            if hovered || cursor { 1. } else { 0. },
                        )
                        .into_any_element(),
                    )
                } else {
                    None
                };
                let id = item.id.clone();
                let hover = session.to_string();
                let element = h_flex()
                    .id(("crew-line-row", ix))
                    .relative()
                    .w_full()
                    .h(px(ROW))
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .when(cursor, |row| row.bg(palette.hover))
                    .child(motion::hover_fill(
                        ElementId::Name(format!("crew-line-row-hover-{}", item.key).into()),
                        palette.hover,
                        8.,
                    ))
                    .child(mark)
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .truncate()
                            .when(live, |name| {
                                name.font_weight(FontWeight::MEDIUM).text_color(palette.foreground)
                            })
                            .when(!live, |name| name.text_color(palette.text_3()))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .truncate()
                            .text_color(if live { palette.text_2() } else { palette.text_3() })
                            .child(row.model.clone().unwrap_or_default()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(palette.text_2())
                            .child(now_line),
                    )
                    .child(
                        div()
                            .w(px(48.))
                            .flex_none()
                            .text_right()
                            .font_family(crate::pages::ui::MONO)
                            .text_size(px(11.5))
                            .font_features(super::rows::tabular())
                            .text_color(palette.text_3())
                            .child(row.time_label(now).unwrap_or_else(|| "–".into())),
                    )
                    .child(h_flex().w(px(64.)).flex_none().justify_end().children(action))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if let Some(line) = this.code_state.crew_lines.get_mut(&hover).map(|line| &mut line.state) {
                            let next = if *hovered {
                                Some(ix)
                            } else if line.hover_row == Some(ix) {
                                None
                            } else {
                                line.hover_row
                            };
                            if line.hover_row != next {
                                line.hover_row = next;
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.inspect_subagent(id.clone(), window, cx);
                    }));
                if closing {
                    // Closing: the rows fade together, then the height folds.
                    motion::fade_out(
                        element,
                        ElementId::Name(format!("crew-line-row-out-{}-{}", line.opening, item.key).into()),
                    )
                    .into_any_element()
                } else {
                    arrive_after(
                        element,
                        ElementId::Name(format!("crew-line-row-in-{}-{}", line.opening, item.key).into()),
                        STAGGER * ix as u32,
                    )
                    .into_any_element()
                }
            });
        let foot_words = if more > 0 {
            more_line(more)
        } else {
            "Open Overview".to_string()
        };
        let foot = h_flex()
            .id("crew-line-foot")
            .h(px(FOOT))
            .px(px(8.))
            .justify_end()
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(palette.text_3())
            .cursor_pointer()
            .hover(|style| style.text_color(palette.text_2()))
            .child(foot_words)
            .child(
                div()
                    .font_family(crate::pages::ui::MONO)
                    .text_size(px(11.))
                    .child(crate::key_bindings::label(Tool::Agents.shortcut_id())),
            )
            .on_click(cx.listener(|this, _, window, cx| this.pick_tool(Tool::Agents, window, cx)));
        v_flex()
            .w_full()
            .pt(px(PAD_TOP))
            .pb(px(PAD_BOTTOM))
            .children(body)
            .child(foot)
            .into_any_element()
    }

    /// Open or close session `id`'s line.
    pub(in crate::workspace) fn crew_line_toggle(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.crew_line_mut(id, cx) else {
            return;
        };
        let focus = line.focus.clone();
        let state = &mut line.state;
        state.open = !state.open;
        state.asking = false;
        state.cursor = None;
        if state.open {
            state.opening += 1;
            state.closed_at = None;
        } else {
            closed(state, cx);
        }
        focus.focus(window, cx);
        cx.notify();
    }

    /// Stop all asks (`ask`), or Cancel puts it back.
    fn crew_line_ask(&mut self, id: &str, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(line) = self.code_state.crew_lines.get_mut(id) {
            line.state.asking = ask;
            if ask {
                line.state.asked += 1;
            }
            line.focus.clone().focus(window, cx);
            cx.notify();
        }
    }

    /// A key on session `id`'s line; true when the line took it.
    pub(super) fn crew_line_key(
        &mut self,
        id: &str,
        pressed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(crew) = self.crew() else {
            return false;
        };
        let caps = self
            .side
            .agents
            .as_ref()
            .and_then(|state| state.summary.as_ref())
            .and_then(|summary| summary.capabilities.as_deref());
        let Some(since) = self.code_state.crew_lines.get(id).map(|line| line.state.since) else {
            return false;
        };
        let rows = line_rows(crew, since, caps);
        let shown = group_split(rows.len()).0;
        let Some(line) = self.code_state.crew_lines.get_mut(id).map(|line| &mut line.state) else {
            return false;
        };
        let opening = line.open;
        match key(line, pressed, shown) {
            Act::Pass => return false,
            Act::Moved => {
                if opening && !line.open {
                    closed(line, cx);
                }
            }
            Act::Toggle => {
                self.crew_line_toggle(id, window, cx);
                if let Some(line) = self.code_state.crew_lines.get_mut(id)
                    && line.state.open
                    && shown > 0
                {
                    line.state.cursor = Some(0);
                }
            }
            Act::Open(ix) => self.inspect_subagent(rows[ix].id.clone(), window, cx),
            Act::Stop(ix) => self.crew_line_stop(id, &rows[ix].stop, cx),
        }
        cx.notify();
        true
    }

    /// Stop one row: a sub-agent's task as the Agents tab does, a subsession as its own Stop does. It does not ask.
    fn crew_line_stop(&mut self, session: &str, stop: &Stop, cx: &mut Context<Self>) {
        match stop {
            Stop::Task(task) => {
                self.agent_action("wb_task_stop", json!({"threadId": session, "taskId": task}), false, cx);
            }
            Stop::Session(id) => {
                if let Some(runs) = self.runs(id) {
                    runs.stop(id.clone());
                }
            }
            Stop::No => {}
        }
        cx.notify();
    }

    /// Stop every live agent and subsession: the tree the crew line's Stop stops (`crew_line.rs`).
    fn crew_line_stop_all(&mut self, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(runs) = self.runs(session) {
            runs.stop(session.to_string());
        }
        if let Some(line) = self.code_state.crew_lines.get_mut(session) {
            line.state.asking = false;
            line.focus.clone().focus(window, cx);
        }
        if let Some(state) = &mut self.side.agents {
            state.next = Instant::now();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{crew_waits, pill, waiting_line};
    use nexus_workbench::crew_fold::{CrewCounts, fold_crew};
    use nexus_workbench::event::SessionAgent;

    #[test]
    fn the_waiting_line_counts_sub_agents_and_who_needs_you() {
        assert_eq!(waiting_line(1, 0, 0), "Waiting on 1 sub-agent");
        assert_eq!(waiting_line(3, 0, 0), "Waiting on 3 sub-agents");
        assert_eq!(waiting_line(1, 0, 1), "Waiting on 1 sub-agent, it needs you");
        assert_eq!(waiting_line(3, 0, 1), "Waiting on 3 sub-agents, one needs you");
        assert_eq!(waiting_line(3, 0, 2), "Waiting on 3 sub-agents, 2 need you");
    }

    #[test]
    fn the_waiting_line_names_subsessions_apart_from_sub_agents() {
        assert_eq!(waiting_line(0, 1, 0), "Waiting on 1 subsession");
        assert_eq!(waiting_line(0, 1, 1), "Waiting on 1 subsession, it needs you");
        assert_eq!(waiting_line(0, 2, 0), "Waiting on 2 subsessions");
        assert_eq!(
            waiting_line(1, 2, 1),
            "Waiting on 1 sub-agent and 2 subsessions, one needs you"
        );
    }

    #[test]
    fn the_pill_counts_what_runs_and_goes_once_nothing_runs() {
        let mut crew = fold_crew(&[], SessionAgent::Claude);
        assert_eq!(pill(&crew), None);
        let label = |crew: &mut nexus_workbench::crew_fold::Crew, agents, shells, total| {
            crew.counts = CrewCounts {
                agents_running: agents,
                shells_running: shells,
                total,
                ..CrewCounts::default()
            };
            pill(crew).map(|pill| (pill.label, pill.running))
        };
        assert_eq!(label(&mut crew, 2, 0, 2), Some(("2 agents running".into(), true)));
        assert_eq!(
            label(&mut crew, 1, 1, 3),
            Some(("1 agent and 1 command running".into(), true))
        );
        assert_eq!(label(&mut crew, 0, 1, 1), Some(("1 command running".into(), true)));
        // Once all have ended, the bar lets the pill go: the Agents tab keeps them.
        assert_eq!(label(&mut crew, 0, 0, 3), None);
        assert_eq!(label(&mut crew, 0, 0, 1), None);
        // Only a dev server runs: nobody waits on it.
        crew.counts.kept_running = 1;
        assert_eq!(pill(&crew), None);
    }

    #[test]
    fn when_the_crew_line_takes_the_working_lines_place() {
        let mut crew = fold_crew(&[], SessionAgent::Claude);
        crew.counts.agents_running = 2;
        // The lead's turn ended: the crew line shows.
        assert!(crew_waits(&crew, false, false));
        // The lead works: its own working line shows.
        assert!(!crew_waits(&crew, true, false));
        // An approval nobody in the crew holds: "Waiting for you" stays.
        assert!(!crew_waits(&crew, true, true));
        crew.needs.push("a".into());
        assert!(crew_waits(&crew, true, true));
        crew.counts.agents_running = 0;
        assert!(!crew_waits(&crew, false, false));
    }
}
