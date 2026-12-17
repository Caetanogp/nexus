//! The Overview's agents: the header, the lead and the tree under it on hairline branches, and the background
//! commands (`commands.rs`). The lead's row shows even when it works alone, so the tab is never empty.
use super::super::code_dock::text_button;
use super::super::glyph;
use super::super::sidebar::small_button;
use super::subsession_controls;
use super::*;
use crate::crew_route::route_of;
use crate::palette::Palette;
use crate::ui::format::usd_flat;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use std::collections::HashSet;

/// Why a status may be a guess (`agents-section.tsx` `INFERRED`).
const INFERRED: &str = "Read from the session's tool calls: the agent did not report it.";
/// Below this pane width a row's meta (cost or time) drops; the status word stays (board L3).
pub(super) const NARROW: f32 = 300.;
/// Below this pane width a background command keeps its command line readable: "Open in Browser" becomes its globe,
/// and a command that serves a port drops its uptime. 420 fits the label, the port, the uptime and Stop beside a
/// 120 px command line.
const COMPACT: f32 = 420.;

/// How the rows fit the pane's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fit {
    /// Agent rows drop their meta ([`NARROW`]).
    pub narrow: bool,
    /// Command rows shorten their controls ([`COMPACT`]).
    pub compact: bool,
}

impl Fit {
    pub(super) fn of(width: f32) -> Self {
        Self {
            narrow: width < NARROW,
            compact: width < COMPACT,
        }
    }
}

/// The tree's hairline: from a row's left edge to its mark, and the tick's height (`.wb-crew-children`).
const BRANCH_INDENT: f32 = 14.;
const TICK_TOP: f32 = 16.;
/// A row's lead-in: the 14 px fold chevron's slot, 4 px, the 14 px mark, then the 10 px gap to the name. A row's
/// second line starts here, under the name.
const DISCLOSURE: f32 = 14.;
const LINE_INSET: f32 = DISCLOSURE + 4. + 14. + 10.;

/// Numbers that line up (`font-variant-numeric: tabular-nums`).
pub(super) fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// A row's Stop: a small square that names what it stops in its tooltip.
fn stop_square(id: &str, tip: String, p: Palette) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("crew-stop-{id}")))
        .flex_none()
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(div().size(px(8.)).rounded(px(1.5)).bg(p.muted))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

/// A node's state as a mark in a 14px box (Nexus UI `status-mark.tsx`): shape tells the state, hue tells the route.
pub(super) fn crew_mark(node: &AgentNode, route: usize, p: Palette) -> AnyElement {
    let hue = Palette::route(route);
    let dot = |color: Hsla| div().size(px(8.)).rounded_full().bg(color);
    let ring = |color: Hsla| div().size(px(9.)).rounded_full().border(px(1.5)).border_color(color);
    let mark = match status(node) {
        "Working" => dot(hue),
        "Needs you" => ring(hue),
        // Done recedes: a faint check, so it never reads as a route's dot (`success` is route 3's hue).
        "Done" => div().flex().child(glyph(Lucide::Check, p.faint).size(px(12.))),
        "Failed" => dot(p.destructive),
        // Stopped by a person: half a dot, in no route's hue.
        "Stopped" => ring(p.muted).child(div().w(px(3.)).h_full().rounded_l_full().bg(p.muted)),
        // Blocked by policy: a hollow dashed steel ring, never red.
        _ => ring(p.steel()).border_dashed(),
    };
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
        .into_any_element()
}

impl Workspace {
    /// The Agents section: its head (the count, or the keys while the list has them, and the map's button), then the
    /// mini map when shown, the lead and the tree under it, and the finished ones folded at the end.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_agents_section(
        &self,
        crew: &Crew,
        state: &AgentsTool,
        p: Palette,
        width: f32,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::sections::{self, Section};
        let rows = model::folded_rows(crew, state.show_finished, state.cursor.as_deref(), &state.collapsed);
        let holds = sections::Holds {
            count: rows.agents.len(),
            notable: false,
        };
        let open = sections::is_open(Section::Agents, holds, state.sections.get(&Section::Agents).copied());
        // While the list has the keys, the head says what they do in place of the count: nothing below moves.
        let walkable = rows.agents.len() + rows.commands.len() > 1;
        let summary = if focused && walkable {
            crate::motion::fade_to(
                div()
                    .id("agents-key-hints")
                    .debug_selector(|| "agents-key-hints".into())
                    .truncate()
                    .child(sections::key_hints(!rows.commands.is_empty())),
                "agents-key-hints-fade",
                1.,
            )
            .into_any_element()
        } else {
            div().truncate().child(model::summary(crew)).into_any_element()
        };
        let map = self.render_mini_map(crew, state, p, width, cx);
        let action = map.is_some().then(|| {
            let shown = state.show_map;
            small_button("agents-map-toggle", Lucide::Network, p)
                .when(shown, |button| button.bg(p.selected))
                .tooltip(move |window, cx| {
                    Tooltip::new(if shown { "Hide the map" } else { "Show the map" }).build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(state) = &mut this.side.agents {
                        state.show_map = !state.show_map;
                    }
                    cx.notify();
                }))
                .into_any_element()
        });
        let mut body = v_flex().w_full().min_w(px(0.)).gap_1();
        if state.show_map
            && let Some(strip) = map
        {
            body = body.child(strip);
        }
        let body = self.render_crew_list(body, crew, &rows, state, p, width, cx);
        sections::section(
            Section::Agents,
            0,
            open,
            Some(summary),
            action,
            body.into_any_element(),
            p,
            cx,
        )
    }

    /// The tree under the Agents head, and the finished ones folded at the end.
    #[allow(clippy::too_many_arguments)]
    fn render_crew_list(
        &self,
        mut body: Div,
        crew: &Crew,
        rows: &model::Rows,
        state: &AgentsTool,
        p: Palette,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let visible: HashSet<&str> = rows.agents.iter().map(|node| node.id.as_str()).collect();
        let fit = Fit::of(width);
        let top: Vec<&AgentNode> = rows
            .agents
            .iter()
            .copied()
            .filter(|node| node.kind != AgentKind::Lead && crew.children_of(crew.lead()).any(|top| top.id == node.id))
            .collect();
        let mut tree = v_flex()
            .w_full()
            .child(self.crew_row(crew, crew.lead(), state, p, fit.narrow, cx));
        if !top.is_empty() {
            tree = tree.child(self.crew_branch(crew, &top, &visible, state, p, fit, cx));
        }
        body = body.child(tree);
        if rows.hidden > 0 || state.show_finished {
            let hidden = rows.hidden;
            body = body.child(
                div()
                    .id("show-finished-agents")
                    .ml(px(18.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(8.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover).text_color(p.foreground))
                    .child(if state.show_finished {
                        "Show fewer finished".into()
                    } else {
                        format!("{hidden} more finished")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.side.agents {
                            s.show_finished = !s.show_finished;
                        }
                        cx.notify();
                    })),
            );
        }
        if crew.counts.total == 0 {
            // Aligned with the lead's second line.
            body = body.child(
                div()
                    .id("agents-alone")
                    .debug_selector(|| "agents-alone".into())
                    .pl(px(8. + LINE_INSET))
                    .pr(px(8.))
                    .text_size(px(12.))
                    .text_color(p.faint)
                    .child("Sub-agents and subsessions show here when the lead starts them."),
            );
        }
        body
    }

    /// The Commands section (`commands.rs`): every command still running, whoever started it, or nothing when none
    /// runs.
    pub(super) fn render_commands_section(
        &self,
        crew: &Crew,
        state: &AgentsTool,
        p: Palette,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use super::sections::{self, Section};
        let commands = model::live_commands(crew);
        let holds = sections::Holds {
            count: commands.len(),
            notable: commands.iter().any(|node| model::port_of(node).is_some()),
        };
        if !sections::shows(Section::Commands, holds) {
            return None;
        }
        let open = sections::is_open(
            Section::Commands,
            holds,
            state.sections.get(&Section::Commands).copied(),
        );
        let fit = Fit::of(width);
        let shown = model::shown_commands(&commands, state.show_all_commands, state.cursor.as_deref());
        let rows = shown
            .shown
            .iter()
            .map(|node| self.command_row(crew, node, state, p, fit, cx))
            .collect();
        let fold = (shown.hidden > 0 || (state.show_all_commands && commands.len() > model::COMMANDS_SHOWN))
            .then_some(shown.hidden);
        let on_toggle = cx.listener(|this, _, _, cx| {
            if let Some(state) = &mut this.side.agents {
                state.show_all_commands = !state.show_all_commands;
            }
            cx.notify();
        });
        let body = commands::command_rows(rows, fold, state.show_all_commands, on_toggle, p);
        let summary = div().child(format!("{} running", commands.len())).into_any_element();
        Some(sections::section(
            Section::Commands,
            commands.len(),
            open,
            Some(summary),
            None,
            body,
            p,
            cx,
        ))
    }

    /// Children on a hairline branch: a 1px line down their left, a short tick to each row.
    #[allow(clippy::too_many_arguments)]
    fn crew_branch(
        &self,
        crew: &Crew,
        children: &[&AgentNode],
        visible: &HashSet<&str>,
        state: &AgentsTool,
        p: Palette,
        fit: Fit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut branch = v_flex().relative().w_full().ml(px(4.)).pl(px(BRANCH_INDENT)).child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom(px(BRANCH_INDENT))
                .w(px(1.))
                .bg(p.border),
        );
        for &node in children {
            let grandchildren: Vec<&AgentNode> = crew
                .children_of(node)
                .filter(|child| visible.contains(child.id.as_str()))
                .collect();
            let mut item = v_flex()
                .relative()
                .w_full()
                .child(
                    div()
                        .absolute()
                        .top(px(TICK_TOP))
                        .left(px(-BRANCH_INDENT))
                        .w(px(9.))
                        .h(px(1.))
                        .bg(p.border),
                )
                .child(self.crew_row(crew, node, state, p, fit.narrow, cx));
            if !grandchildren.is_empty() {
                item = item.child(self.crew_branch(crew, &grandchildren, visible, state, p, fit, cx));
            }
            let item = if !cx.reduce_motion() && state.arriving.contains_key(&node.id) {
                item.overflow_hidden()
                    .with_animation(
                        SharedString::from(format!("crew-arrive-{}-{}", state.epoch, node.id)),
                        Animation::new(crate::motion::UI_LONG).with_easing(crate::motion::ease_out),
                        |item, progress| item.max_h(px(2000. * progress)).opacity(progress),
                    )
                    .into_any_element()
            } else {
                item.into_any_element()
            };
            branch = branch.child(item);
        }
        branch.into_any_element()
    }

    /// An agent's row: mark, name and status word; what it does and its meta under them. Needs you: its ring, while
    /// the card on top holds the request (`needs_card.rs`). Space: its last three steps under it.
    fn crew_row(
        &self,
        crew: &Crew,
        node: &AgentNode,
        state: &AgentsTool,
        p: Palette,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = node.id.clone();
        let lead = node.kind == AgentKind::Lead;
        let live = node.status.is_live();
        let needs = node.status == AgentStatus::Needs;
        let route = route_of(crew, &node.id);
        let policy = crate::code::policy_of(node.status, node.reason.as_deref());
        let line = if let Some(policy) = policy {
            Some(if policy.is_empty() {
                "Blocked by policy".to_string()
            } else {
                format!("Blocked by policy: {policy}")
            })
        } else if needs {
            // The card on top says what it asks (`needs_card.rs`).
            None
        } else if live {
            node.last.as_ref().map(|s| s.text.clone())
        } else if lead {
            None
        } else {
            node.summary.clone().or(node.last.as_ref().map(|s| s.text.clone()))
        };
        let meta = (!lead)
            .then(|| match node.cost_usd.filter(|_| self.shows_usd()) {
                Some(cost) => Some(usd_flat(cost)),
                None if live => Some(crew_fold::elapsed(
                    (node.ended_at.unwrap_or(crate::code::now_ms()) - node.started_at).max(0),
                )),
                None if node.steps > 0 => Some(format!(
                    "{} {}",
                    node.steps,
                    if node.steps == 1 { "step" } else { "steps" }
                )),
                None => None,
            })
            .flatten()
            .filter(|_| !narrow);
        let name: AnyElement = if lead {
            let model = node
                .model
                .clone()
                .or_else(|| state.summary.as_ref().and_then(|s| s.model.clone()))
                .map(|m| crate::code::model_label(&m))
                .unwrap_or_else(|| crew_fold::agent_name(crew.provider).to_string());
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .child(div().flex_none().text_color(p.strong).child("Lead"))
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .text_color(p.faint)
                        .child(format!(" · {model}")),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_color(p.strong)
                .child(if node.kind == AgentKind::Linked {
                    format!("{} · {}", node.title, crew_fold::agent_name(node.provider))
                } else {
                    node.title.clone()
                })
                .into_any_element()
        };
        let inferred = node.status_source == StatusSource::Inferred;
        let word = div()
            .id(SharedString::from(format!("crew-word-{id}")))
            .flex_none()
            .text_size(px(12.))
            .text_color(if needs { p.foreground } else { p.muted })
            .child(status(node))
            // GPUI draws no dotted underline: a dashed bottom edge stands in for it.
            .when(inferred, |word| {
                word.border_b_1()
                    .border_dashed()
                    .border_color(p.faint)
                    .tooltip(|window, cx| Tooltip::new(INFERRED).build(window, cx))
            });
        let cursor = state.cursor.as_deref() == Some(node.id.as_str());
        let peek = state.peek.as_deref() == Some(node.id.as_str());
        // The commands it keeps running live in Commands; its row counts them.
        let commands = model::commands_of(crew, node);
        let commands = (commands > 0 && !narrow).then(|| {
            h_flex()
                .flex_none()
                .gap(px(3.))
                .text_size(px(12.))
                .font_features(tabular())
                .text_color(p.faint)
                .child(glyph(Lucide::SquareTerminal, p.faint).size(px(12.)))
                .child(commands.to_string())
        });
        let mut row = v_flex()
            .id(SharedString::from(format!("crew-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("crew-row-{id}")
            })
            .w_full()
            .min_w(px(0.))
            .p(px(8.))
            .gap(px(2.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .when(cursor, |s| s.bg(p.selected))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.))
                    .gap(px(10.))
                    .text_size(px(13.))
                    .child(
                        h_flex()
                            .flex_none()
                            .gap(px(4.))
                            .child(self.crew_disclosure(crew, node, state, p, cx))
                            .child(crew_mark(node, route, p)),
                    )
                    .child(name)
                    .children(commands)
                    .child(word)
                    .children(self.subsession_stop(node, p, cx))
                    .child(glyph(Lucide::ChevronRight, p.faint).size(px(14.))),
            );
        if line.is_some() || meta.is_some() {
            row = row.child(
                h_flex()
                    .w_full()
                    .min_w(px(0.))
                    .pl(px(LINE_INSET))
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(p.faint)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(crew_fold::first_line(line.as_deref().unwrap_or(""), 180)),
                    )
                    .children(meta.map(|meta| div().flex_none().font_features(tabular()).child(meta))),
            );
        }
        if peek {
            let steps = model::peek(&state.events, node);
            row = row.child(
                v_flex()
                    .ml(px(LINE_INSET))
                    .mt(px(4.))
                    .p(px(8.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    // Ink, not the pane's own fill: it reads on the selected row too.
                    .bg(p.hover)
                    .font_family(crate::pages::ui::MONO)
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .when(steps.is_empty(), |b| b.child("No steps yet."))
                    .children(steps.into_iter().map(|step| div().truncate().child(step))),
            );
        }
        row.on_click(cx.listener(move |this, _, window, cx| {
            if let Some(state) = &this.side.agents {
                state.focus.focus(window, cx);
            }
            this.open_agent_detail(id.clone(), cx);
        }))
        .into_any_element()
    }

    /// A command left running: its command line, the port it serves and how long it ran, Stop, and Open in Browser
    /// when it printed a port. In a compact pane the command line keeps the room: Open in Browser shows as its globe,
    /// and a command with a port drops its uptime. A command a sub-agent started names that agent under it, in its
    /// route's hue.
    pub(super) fn command_row(
        &self,
        crew: &Crew,
        node: &AgentNode,
        state: &AgentsTool,
        p: Palette,
        fit: Fit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = model::command_owner(crew, node).map(|owner| {
            h_flex()
                .w_full()
                .min_w(px(0.))
                .pl(px(8. + 14. + 10.))
                .pr(px(8.))
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(p.faint)
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(Palette::route(route_of(crew, &owner.id))),
                )
                .child(div().min_w(px(0.)).truncate().child(owner.title.clone()))
        });
        let row = self.command_line(node, state, p, fit, cx);
        match owner {
            None => row,
            Some(owner) => v_flex()
                .w_full()
                .min_w(px(0.))
                .pb(px(4.))
                .child(row)
                .child(owner.mt(px(-4.)))
                .into_any_element(),
        }
    }

    /// A command's own line: see [`Self::command_row`].
    fn command_line(
        &self,
        node: &AgentNode,
        state: &AgentsTool,
        p: Palette,
        fit: Fit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = node.id.clone();
        let live = node.status.is_live();
        let port = model::port_of(node);
        let uptime = !(fit.compact && port.is_some());
        let facts = [
            port.as_ref().map(|port| format!(":{port}")),
            if !live {
                Some(status(node).to_string())
            } else if uptime {
                Some(format!(
                    "up {}",
                    crew_fold::elapsed((crate::code::now_ms() - node.started_at).max(0))
                ))
            } else {
                None
            },
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let caps: Option<&AgentCapabilities> = state.summary.as_ref().and_then(|s| s.capabilities.as_deref());
        let stop = (crew_fold::controls_of(node, caps).stop.available && self.runs(&state.id).is_some())
            .then(|| node.task_id.clone())
            .flatten()
            .filter(|_| !state.busy);
        let thread = state.id.clone();
        let cursor = state.cursor.as_deref() == Some(node.id.as_str());
        h_flex()
            .id(SharedString::from(format!("crew-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("crew-command-{id}")
            })
            .w_full()
            .min_w(px(0.))
            .px(px(8.))
            .py(px(6.))
            .gap(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .when(cursor, |s| s.bg(p.selected))
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(Lucide::SquareTerminal, p.muted).size(px(13.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(crate::pages::ui::MONO)
                    .text_size(px(12.))
                    .text_color(p.strong)
                    .child(node.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .font_features(tabular())
                    .text_color(p.muted)
                    .child(facts),
            )
            .when_some(port.filter(|_| live), |row, port| {
                let url = format!("http://localhost:{port}");
                let tip = format!("Open {url} in the Browser");
                let id = SharedString::from(format!("crew-browse-{id}"));
                let button = if fit.compact {
                    small_button(id, Lucide::Globe, p)
                } else {
                    text_button(id, "Open in Browser", false, p)
                };
                row.child(
                    button
                        .flex_none()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.show_in_side_browser(&url, window, cx);
                        })),
                )
            })
            .when_some(stop, |row, task| {
                let title = node.title.clone();
                row.child(
                    stop_square(&id, format!("Stop {title}"), p).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.agent_action("wb_task_stop", json!({"threadId": thread, "taskId": task}), false, cx);
                    })),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(state) = &this.side.agents {
                    state.focus.focus(window, cx);
                }
                this.open_agent_detail(id.clone(), cx);
            }))
            .into_any_element()
    }

    /// A row's fold chevron, in a 14 px slot before its mark: it folds the agents under it, as ← → do, and turns a
    /// quarter as they open (`COLLAPSE`). A row with no agents under it keeps the slot empty, so the marks line up.
    fn crew_disclosure(
        &self,
        crew: &Crew,
        node: &AgentNode,
        state: &AgentsTool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::motion::TweenExt as _;
        let slot = div()
            .flex_none()
            .size(px(DISCLOSURE))
            .flex()
            .items_center()
            .justify_center();
        if !crew.children_of(node).any(|child| child.kind != AgentKind::Shell) {
            return slot.into_any_element();
        }
        let id = node.id.clone();
        let open = !state.collapsed.contains(&id);
        let chevron = glyph(Lucide::ChevronRight, p.icon).size(px(12.)).with_tween(
            SharedString::from(format!("crew-fold-chevron-{id}")),
            if open { 0.25 } else { 0. },
            crate::motion::Tween::new(crate::motion::COLLAPSE, crate::motion::ease_out),
            |icon, quarter| icon.transform(Transformation::rotate(percentage(quarter))),
        );
        slot.id(SharedString::from(format!("crew-fold-{id}")))
            .rounded(px(4.))
            .hover(|s| s.bg(p.hover))
            .child(chevron)
            .tooltip(move |window, cx| {
                Tooltip::new(if open {
                    "Fold the agents under it"
                } else {
                    "Show the agents under it"
                })
                .build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(state) = &mut this.side.agents
                    && !state.collapsed.remove(&id)
                {
                    state.collapsed.insert(id.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// A subsession row's Stop (`subsession_controls::row_stop`): the person's Stop on that session, which reaches the
    /// subsessions it started too. The lead's turn goes on.
    fn subsession_stop(&self, node: &AgentNode, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = subsession_controls::session_of(node)?;
        let session = subsession_controls::row_stop(node, self.runs(session).is_some())?;
        let tip = format!("Stop {} and the subsessions it started", node.title);
        Some(
            stop_square(&node.id, tip, p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(runs) = this.runs(&session) {
                        runs.stop(session.clone());
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// How many sub-agents are live, when any are: the count the Agents tab shows.
    pub(in crate::workspace) fn agents_live_count(&self) -> Option<usize> {
        Some(model::live_count(self.crew()?)).filter(|count| *count > 0)
    }

    /// The Agents tab's label extras: how many sub-agents are live, and a ring while one needs you, in the waiting
    /// agent's route hue (amber when the lead itself asks). Shown while another tab is chosen too.
    pub(in crate::workspace) fn agents_tab_badge(&self, p: Palette) -> Option<AnyElement> {
        let crew = self.crew()?;
        let count = model::live_count(crew);
        let ring = model::waiting_hue(crew);
        if count == 0 && ring.is_none() {
            return None;
        }
        Some(
            div()
                .debug_selector(|| "side-tab-agents-count".into())
                .flex_none()
                .min_w(px(16.))
                .h(px(16.))
                .px(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(p.hover)
                .when_some(ring, |badge, hue| badge.border(px(1.5)).border_color(hue))
                .font_features(tabular())
                .text_size(px(10.5))
                .text_color(p.foreground)
                .child(count.to_string())
                .into_any_element(),
        )
    }
}
