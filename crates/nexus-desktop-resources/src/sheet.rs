//! The session sheet (boards R1–R4): a click on a row opens it over the list's numbers. It splits the session's use by
//! what holds it, on Memory, CPU, Disk I/O or Disk space, with a sparkline of the last ten minutes. A command can stop
//! on its own; a subsession opens its own sheet, with a way back. ↑ ↓ move to the next session, Esc or ✕ closes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Context, ElementId, FontWeight, Hsla, SharedString, div, px,
    relative,
};
use nexus_desktop_ui::buttons::{disclosure, glyph};
use nexus_desktop_ui::format::disk_size;
use nexus_desktop_ui::glass::FloatingGround as _;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens::radius;
use nexus_resources::breakdown::{Breakdown, Group, Item, Metric, Part};

use crate::disk_rules::WorktreeRow;
use crate::host::SessionRow;
use crate::leaving::{Entry, Leaving};
use crate::page::ResourcesPage;
use crate::page_motion;
use crate::sampling::Sampling;
use crate::session_list::{self, State};
use crate::sheet_rules::{self, SheetMetric};

/// How far the sheet travels as it comes and goes, with its fade: the Workbench drawer's (`pane_motion.rs`).
pub const SHEET_SLIDE: f32 = 16.;
/// How long it comes and goes: the Workbench drawer's `PANEL`, both ways.
pub const SHEET_MOTION: std::time::Duration = motion::PANEL;
/// A command's row in a group.
const ITEM_H: f32 = 40.;
/// Columns in the sparkline.
const SPARK_BUCKETS: usize = 72;

/// The open sheet's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub id: String,
    pub metric: SheetMetric,
    /// Groups the person opened or closed, against the default (the largest open).
    pub toggled: HashSet<Part>,
    /// Clearing build output is under way.
    pub clearing: bool,
    /// What the last action said, when it failed.
    pub error: Option<String>,
    /// The numbers it draws, built once per sample ([`ResourcesPage::sheet_sampled`]).
    pub data: Arc<SheetData>,
    /// How many times `data` was built: once per sample, and when the sheet opens or its metric changes.
    pub builds: u32,
}

/// The open sheet's numbers for its session and metric. A sample, a new session or a new metric builds them again;
/// drawing only reads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetData {
    /// The computer's CPUs, for the CPU captions.
    pub cpus: u32,
    pub total: f64,
    /// The groups, the largest by the metric first, their items too.
    pub groups: Vec<Group>,
    /// The group that opens by itself.
    pub opens: Option<Part>,
    /// The first processes an item's Stop may end ([`Breakdown::stoppable`]).
    pub stoppable: HashSet<u32>,
    /// The sparkline's columns.
    pub spark: Vec<f32>,
}

impl SheetData {
    /// The sheet's numbers for session `id` by `metric`, from the latest sample.
    pub fn build(id: &str, metric: SheetMetric, sampling: &Sampling) -> Self {
        let latest = sampling.latest();
        let cpus = latest.map_or(0, |latest| latest.system.cpus);
        let Some(metric) = metric.process() else {
            return Self {
                cpus,
                ..Self::default()
            };
        };
        let breakdown = latest
            .map(|latest| Breakdown::of(id, &latest.procs, sampling.parents()))
            .unwrap_or_default();
        let groups = breakdown.ordered(metric);
        let opens = groups
            .first()
            .filter(|group| group.usage.value(metric) > 0.0)
            .map(|group| group.part);
        let stoppable = groups
            .iter()
            .flat_map(|group| &group.items)
            .map(|item| item.pid)
            .filter(|pid| breakdown.stoppable(*pid))
            .collect();
        Self {
            cpus,
            total: breakdown.total.value(metric),
            groups,
            opens,
            stoppable,
            spark: sheet_rules::spark(&sampling.history().series(id, metric), SPARK_BUCKETS),
        }
    }
}

/// Each group's commands as last drawn, and those that stopped, while they fade and fold (board X1).
pub type SheetItems = RefCell<HashMap<Part, Leaving<Item>>>;

/// The five grey steps of the stack and the swatches: data, not decoration.
fn step_color(part: usize, palette: Palette) -> Hsla {
    let steps = [0.9, 0.62, 0.42, 0.28, 0.16];
    palette.foreground.opacity(steps[part.min(steps.len() - 1)])
}

fn part_index(part: Part) -> usize {
    Part::ALL.iter().position(|each| *each == part).unwrap_or(0)
}

impl ResourcesPage {
    pub(crate) fn open_sheet(&mut self, id: &str, cx: &mut Context<Self>) {
        let metric = self.sheet.as_ref().map(|sheet| sheet.metric).unwrap_or_default();
        self.sheet_leaving = None;
        self.sheet = Some(Sheet {
            id: id.to_string(),
            metric,
            ..Sheet::default()
        });
        self.sessions_ui.menu = None;
        self.sheet_sampled(cx);
        cx.notify();
    }

    /// Builds the open sheet's numbers from the latest sample, and its groups' rows. The page calls it when a sample
    /// lands; opening the sheet and switching its metric call it too.
    pub(crate) fn sheet_sampled(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.sheet else { return };
        let data = SheetData::build(&sheet.id, sheet.metric, self.sampling.read(cx));
        sheet.data = Arc::new(data);
        sheet.builds += 1;
        self.update_sheet_items(cx);
    }

    /// Hands each group's items to its leaving list: a command that stopped fades and folds (board X1). It runs when
    /// the groups change, and once more when a row that left has gone.
    fn update_sheet_items(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.sheet else { return };
        let Some(metric) = sheet.metric.process() else { return };
        let view = format!("{}|{metric:?}", sheet.id);
        let now = cx.background_executor().now();
        let animate = !cx.reduce_motion();
        let mut left = false;
        {
            let mut lists = self.sheet_items.borrow_mut();
            for group in &sheet.data.groups {
                let keyed = group
                    .items
                    .iter()
                    .map(|item| (item.pid.to_string(), item.clone()))
                    .collect();
                left |= lists.entry(group.part).or_default().update(&view, keyed, now, animate);
            }
        }
        if left {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(crate::leaving::leave_time()).await;
                this.update(cx, |this, cx| {
                    this.update_sheet_items(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Esc or ✕: the sheet leaves as the Workbench drawer does, back out to the right as it fades, over `PANEL` on the
    /// drawer's in-out curve. Less motion takes it away at once.
    pub(crate) fn close_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet.take() else { return };
        if !cx.reduce_motion() {
            self.sheet_leaves += 1;
            let leave = self.sheet_leaves;
            self.sheet_leaving = Some(sheet);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SHEET_MOTION).await;
                this.update(cx, |this, cx| {
                    // A sheet opened and closed again meanwhile leaves on its own timer.
                    if this.sheet_leaves == leave {
                        this.sheet_leaving = None;
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// ↑ ↓: the sheet moves to the session before or after in the list.
    pub(crate) fn step_sheet(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(sheet) = &self.sheet else { return };
        if let Some(next) = sheet_rules::step(&self.sessions_ui.shown, &sheet.id, step) {
            self.open_sheet(&next, cx);
        }
    }

    fn worktree_row(&self, id: &str, cx: &App) -> Option<WorktreeRow> {
        self.disk
            .read(cx)
            .rows()
            .iter()
            .find(|row| row.listed.thread_id.as_deref() == Some(id))
            .cloned()
    }

    pub(crate) fn clear_output(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.sheet {
            sheet.clearing = true;
            sheet.error = None;
        }
        let reply = self.host.clear_output(path.clone(), cx);
        cx.spawn(async move |this, cx| {
            let result = reply
                .await
                .unwrap_or_else(|_| Err("The app closed the request.".into()));
            this.update(cx, |this, cx| {
                if let Some(sheet) = &mut this.sheet {
                    sheet.clearing = false;
                    sheet.error = result.err();
                }
                crate::disk_scan::forget(&path);
                this.rescan(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn stop_command(&mut self, id: String, pid: u32, cx: &mut Context<Self>) {
        let reply = self.host.stop_process(id, pid, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = reply.await {
                this.update(cx, |this, cx| {
                    if let Some(sheet) = &mut this.sheet {
                        sheet.error = Some(error);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// The sheet, when one is open and its session is still listed, or the one fading out.
    pub(crate) fn render_sheet(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let still = cx.reduce_motion();
        if let Some(sheet) = self.sheet.clone() {
            let id = sheet.id.clone();
            let content = self.render_sheet_content(sheet, palette, cx)?;
            // ↑ ↓ change the session: its content fades in over `HOVER`, the sheet stays.
            let content = content.with_animation(
                ElementId::Name(format!("resources-sheet-body-{id}").into()),
                Animation::new(motion::HOVER).with_easing(motion::standard),
                |content, delta| content.opacity(delta),
            );
            // It comes in as the Workbench drawer does: `SHEET_SLIDE` px from the right as it fades in, over `PANEL`,
            // ease out.
            let panel = if still {
                sheet_panel(palette).child(content).into_any_element()
            } else {
                sheet_panel(palette)
                    .child(content)
                    .with_animation(
                        "resources-sheet-in",
                        Animation::new(SHEET_MOTION).with_easing(motion::ease_out),
                        at_position,
                    )
                    .into_any_element()
            };
            let edge = self.sheet_edge(cx);
            return Some(
                sheet_frame("resources-sheet", self.sheet_width_now())
                    .child(panel)
                    .child(edge)
                    .into_any_element(),
            );
        }
        let leaving = self.sheet_leaving.clone()?;
        let content = self.render_sheet_content(leaving, palette, cx)?;
        Some(
            sheet_frame("resources-sheet-leaving", self.sheet_width_now())
                .child(sheet_panel(palette).child(content).with_animation(
                    "resources-sheet-out",
                    Animation::new(SHEET_MOTION).with_easing(leave_curve),
                    |panel, delta| at_position(panel, 1. - delta),
                ))
                .into_any_element(),
        )
    }

    fn render_sheet_content(&self, sheet: Sheet, palette: Palette, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        let row = self.sessions.iter().find(|row| row.id == sheet.id)?.clone();
        let state = State::of(&row, &self.holds);
        let cpus = sheet.data.cpus;
        let body = match sheet.metric.process() {
            Some(metric) => self
                .render_process_split(&sheet, &row, metric, palette, cx)
                .into_any_element(),
            None => {
                let worktree = self.worktree_row(&row.id, cx);
                self.render_disk_split(&sheet, worktree, palette, cx).into_any_element()
            }
        };
        Some(
            v_flex()
                .gap(px(16.))
                .child(self.render_sheet_top(&row, palette, cx))
                .child(self.render_sheet_actions(&row, state, palette, cx))
                .child(render_metric_switch(sheet.metric, palette, cx))
                .when_some(sheet.error.clone(), |sheet, error| {
                    sheet.child(div().text_size(px(12.5)).text_color(palette.destructive).child(error))
                })
                .child(body)
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(palette.faint)
                        .child(sheet_rules::foot(sheet.metric, cpus)),
                ),
        )
    }

    fn render_sheet_top(&self, row: &SessionRow, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let parent = row
            .parent
            .as_ref()
            .and_then(|parent| self.sessions.iter().find(|each| &each.id == parent))
            .cloned();
        let detail = if parent.is_some() {
            ["Subsession".to_string()]
                .into_iter()
                .chain(row.branch.clone())
                .collect::<Vec<_>>()
                .join(" · ")
        } else {
            session_list::detail(row, &self.sessions)
        };
        h_flex()
            .items_start()
            .gap(px(12.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .when_some(parent, |top, parent| {
                        let id = parent.id.clone();
                        top.child(
                            h_flex()
                                .id("resources-sheet-parent")
                                .debug_selector(|| "resources-sheet-parent".into())
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(palette.muted)
                                .cursor_pointer()
                                .hover(|style| style.text_color(palette.foreground))
                                .child(glyph(Lucide::ChevronLeft, palette.icon).size(px(12.)))
                                .child(parent.title.clone())
                                .on_click(cx.listener(move |this, _, _, cx| this.open_sheet(&id, cx))),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .truncate()
                            .child(row.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .truncate()
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .id("resources-sheet-close")
                    .debug_selector(|| "resources-sheet-close".into())
                    .size(px(28.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(glyph(Lucide::X, palette.icon))
                    .on_click(cx.listener(|this, _, _, cx| this.close_sheet(cx))),
            )
    }

    fn render_sheet_actions(
        &self,
        row: &SessionRow,
        state: State,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let subsessions = crate::session_rules::below(&row.id, &self.sessions).len();
        let words = if subsessions > 0 && state.live() {
            format!("{} · {}", state.label(), session_list::count(subsessions, "subsession"))
        } else {
            state.label()
        };
        let is_subsession = row.parent.is_some();
        let id = row.id.clone();
        h_flex()
            .gap(px(6.))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(if state == State::Working {
                        palette.foreground
                    } else {
                        palette.muted
                    })
                    .child(crate::sessions_tab::state_dot(
                        format!("resources-sheet-dot-{}", row.id),
                        state,
                        cx.reduce_motion(),
                        palette,
                    ))
                    .child(div().truncate().child(words)),
            )
            .child(
                sheet_button(
                    "resources-sheet-open",
                    Lucide::ExternalLink,
                    "Open session",
                    true,
                    palette,
                )
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, window, cx| this.host.open_session(&id, window, cx)
                })),
            )
            .when(state.live(), |acts| {
                let label = if is_subsession { "Stop" } else { "Stop all" };
                acts.child(
                    sheet_button("resources-sheet-stop", Lucide::Square, label, false, palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.host.stop(&id, cx))),
                )
            })
    }

    fn render_process_split(
        &self,
        sheet: &Sheet,
        row: &SessionRow,
        metric: Metric,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let data = &sheet.data;
        let groups = &data.groups;
        let open = sheet_rules::open_parts(data.opens, &sheet.toggled);
        let total = data.total;
        let cpus = data.cpus;
        // The stack keeps the parts' order on every metric, so a switch resizes each segment in place (board X1).
        let stack = Part::ALL
            .iter()
            .map(|part| {
                let value = groups
                    .iter()
                    .find(|group| group.part == *part)
                    .map_or(0., |group| group.usage.value(metric));
                (
                    part.label().to_string(),
                    part_index(*part),
                    (value / total.max(f64::MIN_POSITIVE)) as f32,
                )
            })
            .collect::<Vec<_>>();
        let id = row.id.clone();
        let metric_key = format!("{metric:?}");
        // The total ticks over `UI_LONG` as samples land. A new metric fades its words in over `HOVER`.
        let total_words = page_motion::swap(
            "resources-sheet-total",
            &metric_key,
            page_motion::tick(
                ElementId::Name(format!("resources-sheet-total-{metric_key}").into()),
                total,
                move |value| sheet_rules::number_words(value, metric),
            ),
        );
        v_flex()
            .gap(px(12.))
            .child(
                h_flex()
                    .items_baseline()
                    .gap(px(6.))
                    .child(
                        div()
                            .debug_selector(|| "resources-sheet-total".into())
                            .text_size(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(total_words),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .child(sheet_rules::total_caption(sheet.metric, cpus)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child("Last 10 minutes"),
                    ),
            )
            .child(render_spark(&data.spark, palette))
            .child(render_stack("process", &stack, palette))
            .child(
                v_flex()
                    .debug_selector(|| "resources-sheet-tree".into())
                    .children(groups.iter().map(|group| {
                        let opened = open.contains(&group.part);
                        self.render_group(&id, data, group, opened, metric, palette, cx)
                            .into_any_element()
                    })),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_group(
        &self,
        session: &str,
        data: &SheetData,
        group: &Group,
        open: bool,
        metric: Metric,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let part = group.part;
        let total = data.total;
        let share = if total > 0. {
            group.usage.value(metric) / total
        } else {
            0.
        };
        let key = part.label().replace(' ', "-").to_lowercase();
        let head = h_flex()
            .id(SharedString::from(format!("resources-group-{key}")))
            .debug_selector({
                let key = key.clone();
                move || format!("resources-group-{key}")
            })
            .h(px(32.))
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .child(disclosure(
                SharedString::from(format!("resources-fold-{key}")),
                open,
                palette.icon,
            ))
            .child(
                div()
                    .size(px(10.))
                    .rounded(px(3.))
                    .bg(step_color(part_index(part), palette)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .child(div().text_size(px(13.)).child(part.label()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(sheet_rules::group_note(part, &group.items)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .child(sheet_rules::value_words(&group.usage, metric)),
            )
            .child(
                div()
                    .w(px(40.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(session_list::percent((share * 100.) as f32)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(sheet) = &mut this.sheet
                    && !sheet.toggled.remove(&part)
                {
                    sheet.toggled.insert(part);
                }
                cx.notify();
            }));
        // A command that stops fades, then folds. The group's items fold open and shut over `COLLAPSE`, as its chevron
        // turns (board X1). The leaving lists change only with the groups (`update_sheet_items`): drawing reads them.
        let entries = self
            .sheet_items
            .borrow()
            .get(&part)
            .map(|list| list.entries())
            .unwrap_or_else(|| group.items.iter().cloned().map(Entry::Here).collect());
        let items = v_flex()
            .children(entries.into_iter().map(|entry| {
                match entry {
                    Entry::Here(item) => self
                        .render_item(session, data, item, metric, false, palette, cx)
                        .into_any_element(),
                    Entry::Going(key, item) => page_motion::leave(
                        self.render_item(session, data, item, metric, true, palette, cx),
                        ElementId::Name(format!("resources-item-leaving-{key}").into()),
                        ITEM_H,
                    )
                    .into_any_element(),
                }
            }))
            .into_any_element();
        v_flex().child(head).child(motion::reveal(
            ElementId::Name(format!("resources-group-items-{key}").into()),
            open,
            Some(items),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item(
        &self,
        session: &str,
        data: &SheetData,
        item: Item,
        metric: Metric,
        going: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let pid = item.pid;
        let stoppable = data.stoppable.contains(&pid) && !going;
        let group = SharedString::from(format!("resources-item-{pid}"));
        let session = session.to_string();
        let child = item.session.clone().filter(|_| !going);
        let selector = if going {
            format!("resources-item-leaving-{pid}")
        } else {
            format!("resources-item-{pid}")
        };
        h_flex()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .group(group.clone())
            .min_h(px(ITEM_H))
            .pl(px(36.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(8.))
            .hover(|style| style.bg(palette.hover))
            // A subsession's row opens its own sheet (board R4).
            .when_some(child, |row, child| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_sheet(&child, cx)))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .font_family("monospace")
                            .child(item.label.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(sheet_rules::item_note(&item)),
                    ),
            )
            .when(item.nexus, |row| {
                row.child(
                    div()
                        .px(px(6.))
                        .rounded(px(radius::CONTROL))
                        .border_1()
                        .border_color(palette.border)
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child("Nexus"),
                )
            })
            .when(stoppable, |row| {
                row.child(
                    div().opacity(0.).group_hover(group, |style| style.opacity(1.)).child(
                        crate::sessions_tab::pill(
                            SharedString::from(format!("resources-item-stop-{pid}")),
                            "Stop",
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.stop_command(session.clone(), pid, cx))),
                    ),
                )
            })
            .child(
                div()
                    .w(px(64.))
                    .text_right()
                    .text_size(px(12.5))
                    .child(sheet_rules::value_words(&item.usage, metric)),
            )
    }

    fn render_disk_split(
        &self,
        sheet: &Sheet,
        worktree: Option<WorktreeRow>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(worktree) = worktree else {
            return v_flex()
                .debug_selector(|| "resources-sheet-no-worktree".into())
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child("This session has no worktree on this computer.");
        };
        let Some(size) = worktree.size.clone() else {
            return v_flex()
                .text_size(px(12.5))
                .text_color(palette.muted)
                .child("Measuring…");
        };
        let parts = sheet_rules::disk_parts(&size);
        let total = size.total();
        let stack: Vec<(String, usize, f32)> = parts
            .iter()
            .enumerate()
            .map(|(ix, part)| (part.label.to_string(), ix, part.bytes as f32 / total.max(1) as f32))
            .collect();
        let output = size.output_total();
        let path = worktree.listed.path.clone();
        let live = worktree.listed.live;
        let stop: Vec<String> = worktree.listed.thread_id.iter().filter(|_| live).cloned().collect();
        let free = crate::free_plan::remove(&[&worktree], &stop);
        v_flex()
            .gap(px(12.))
            .child(
                h_flex()
                    .items_baseline()
                    .gap(px(6.))
                    // Clearing build output ticks the total down over `UI_LONG` (board X1).
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(page_motion::swap(
                                "resources-sheet-total",
                                "disk",
                                page_motion::tick("resources-sheet-total-disk", total as f64, |bytes| {
                                    disk_size(bytes.max(0.) as u64)
                                }),
                            )),
                    )
                    .child(div().text_size(px(12.5)).text_color(palette.muted).child("on disk")),
            )
            .child(render_stack("disk", &stack, palette))
            .child(v_flex().children(parts.iter().enumerate().map(|(ix, part)| {
                let share = part.bytes as f32 / total.max(1) as f32 * 100.;
                h_flex()
                    .h(px(32.))
                    .gap(px(8.))
                    .child(div().size(px(10.)).rounded(px(3.)).bg(step_color(ix, palette)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(6.))
                            .child(div().text_size(px(13.)).child(part.label))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(palette.faint)
                                    .child(part.note),
                            ),
                    )
                    .child(div().text_size(px(12.5)).child(disk_size(part.bytes)))
                    .child(
                        div()
                            .w(px(40.))
                            .text_right()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(session_list::percent(share)),
                    )
            })))
            .when_some(worktree.can_go, |split, can_go| {
                split.child(
                    h_flex()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .text_color(palette.muted)
                        .when(can_go.can_go(), |line| line.child(glyph(Lucide::Check, palette.icon)))
                        .child(can_go.reason()),
                )
            })
            .child(
                h_flex()
                    .gap(px(6.))
                    .when(output > 0, |acts| {
                        let label = if sheet.clearing {
                            "Clearing…".to_string()
                        } else {
                            format!("Clear build output · {}", disk_size(output))
                        };
                        acts.child(
                            h_flex()
                                .id("resources-sheet-clear")
                                .debug_selector(|| "resources-sheet-clear".into())
                                .h(px(26.))
                                .px(px(10.))
                                .gap(px(6.))
                                .rounded_full()
                                .border_1()
                                .border_color(palette.border)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .when(live || sheet.clearing, |button| button.opacity(0.5))
                                .when(!live && !sheet.clearing, |button| {
                                    button.cursor_pointer().hover(|style| style.bg(palette.hover)).on_click(
                                        cx.listener(move |this, _, _, cx| this.clear_output(path.clone(), cx)),
                                    )
                                })
                                .child(glyph(Lucide::Eraser, palette.icon))
                                .child(label),
                        )
                    })
                    // "Free disk…" removes the worktree and keeps the branch, after the same confirmation as the Disk
                    // tab's. While the agent runs it stops it first.
                    .when(!free.is_empty(), |acts| {
                        acts.child(
                            h_flex()
                                .id("resources-sheet-free")
                                .debug_selector(|| "resources-sheet-free".into())
                                .h(px(26.))
                                .px(px(10.))
                                .gap(px(6.))
                                .rounded_full()
                                .border_1()
                                .border_color(palette.border)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|style| style.bg(palette.hover))
                                .child(glyph(Lucide::Trash, palette.icon))
                                .child(if live { "Stop and free disk…" } else { "Free disk…" })
                                .on_click(cx.listener(move |this, _, _, cx| this.ask_to_free(free.clone(), cx))),
                        )
                    }),
            )
    }
}

/// The panel at `position` of its way in: 0 is `SHEET_SLIDE` px to the right and clear, 1 in place and solid.
fn at_position<E: Styled>(panel: E, position: f32) -> E {
    panel.opacity(position).left(px(SHEET_SLIDE * (1. - position)))
}

/// The Workbench drawer's curve for leaving (`pane_motion.rs`): `cubic-bezier(0.65, 0, 0.35, 1)`.
fn leave_curve(t: f32) -> f32 {
    motion::cubic_bezier(0.65, 0., 0.35, 1., t)
}

/// The sheet's place over the right side of the page, `width` wide. It holds the panel, which moves inside it.
fn sheet_frame(id: &'static str, width: f32) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .occlude()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(width))
        .overflow_hidden()
}

/// What a drag of the sheet's edge carries. The page follows it (`on_drag_move`); it draws nothing under the pointer.
pub struct SheetResize;

impl gpui_kit::Render for SheetResize {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Keeps the page's width as laid out, for the sheet's widest.
pub(crate) fn measure_page(width: std::rc::Rc<std::cell::Cell<f32>>) -> impl IntoElement {
    gpui_kit::canvas(
        move |bounds, _, _| width.set(f32::from(bounds.size.width)),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

impl ResourcesPage {
    /// The sheet's width now: as dragged, held to the page's room. Before the page's first layout, only to the
    /// narrowest.
    pub(crate) fn sheet_width_now(&self) -> f32 {
        let page = self.page_width.get();
        let page = if page > 0. { page } else { f32::INFINITY };
        sheet_rules::sheet_width(self.sheet_width, page)
    }

    /// A drag or a key gives the sheet `width`; it is saved once it holds for a moment.
    pub(crate) fn resize_sheet(&mut self, width: f32, cx: &mut Context<Self>) {
        if width == self.sheet_width {
            return;
        }
        self.sheet_width = width;
        if let Some(keep) = self.keep_sheet_width {
            self._save_sheet_width = Some(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(SAVE_WIDTH_AFTER).await;
                cx.background_executor().spawn(async move { keep(width) }).await;
            }));
        }
        cx.notify();
    }

    /// The sheet's left edge: 6 px over its border, dragged to set the width; ← → step it once it has the keys, and a
    /// double click puts back the default. As the Workbench's edge (`side_pane.rs`).
    fn sheet_edge(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("resources-sheet-resize")
            .debug_selector(|| "resources-sheet-resize".into())
            .absolute()
            .top_0()
            .left_0()
            .w(px(6.))
            .h_full()
            .cursor_col_resize()
            .track_focus(&self.sheet_edge)
            .tab_index(0)
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    window.focus(&this.sheet_edge, cx);
                    // The frame occludes the list, so a press here never reaches a row. Only the double click stops,
                    // as the Workbench's edge does: a single press must go on to start the drag.
                    if event.click_count == 2 {
                        this.resize_sheet(sheet_rules::SHEET_DEFAULT_W, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                let page = this.page_width.get();
                let page = if page > 0. { page } else { f32::INFINITY };
                if let Some(width) = sheet_rules::sheet_key_width(this.sheet_width_now(), page, &event.keystroke.key) {
                    this.resize_sheet(width, cx);
                    cx.stop_propagation();
                }
            }))
            .on_drag(SheetResize, |_, _, _, cx| cx.new(|_| SheetResize))
    }
}

/// How long a width holds before it is saved: a drag saves once, when it settles.
const SAVE_WIDTH_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// The sheet's surface: it scrolls. It floats over the list, so it lies on the floating ground as the Workbench's
/// drawer, menus and dialogs do (`glass::FloatingGround`): solid on an opaque window, and on Frost or Glass the
/// floating tier over a backdrop blur at the Transparency setting's Blur, so the rows under it blur instead of reading
/// through. Its glass stays on the frame while the content scrolls.
fn sheet_panel(palette: Palette) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id("resources-sheet-panel")
        .debug_selector(|| "resources-sheet-panel".into())
        .relative()
        .size_full()
        .floating_scroll_ground(0., palette.pop, &palette)
        .border_l_1()
        .border_color(palette.border)
        .overflow_y_scroll()
        .p(px(20.))
}

/// The metric switch across the sheet's width.
fn render_metric_switch(metric: SheetMetric, palette: Palette, cx: &mut Context<ResourcesPage>) -> impl IntoElement {
    h_flex()
        .p(px(2.))
        .gap(px(2.))
        .border_1()
        .border_color(palette.border)
        .rounded_full()
        .children(SheetMetric::ALL.into_iter().map(|each| {
            let on = each == metric;
            let key = each.label().replace([' ', '/'], "").to_lowercase();
            h_flex()
                .id(SharedString::from(format!("resources-metric-{key}")))
                .debug_selector(move || format!("resources-metric-{key}"))
                .flex_1()
                .h(px(26.))
                .justify_center()
                .rounded_full()
                .text_size(px(12.5))
                .cursor_pointer()
                .text_color(if on { palette.foreground } else { palette.muted })
                .when(on, |segment| {
                    segment.bg(palette.selected).font_weight(FontWeight::MEDIUM)
                })
                .child(each.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(sheet) = &mut this.sheet {
                        sheet.metric = each;
                        sheet.toggled.clear();
                    }
                    this.sheet_sampled(cx);
                    cx.notify();
                }))
        }))
}

/// The last ten minutes as columns, newest on the right, over a baseline.
fn render_spark(columns: &[f32], palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(|| "resources-sheet-spark".into())
        .h(px(36.))
        .items_end()
        .justify_end()
        .gap(px(1.))
        .border_b_1()
        .border_color(palette.border)
        .children(columns.iter().map(|value| {
            div()
                .w(px(5.))
                .h(relative(value.clamp(0.03, 1.)))
                .rounded_t(px(1.))
                .bg(palette.muted)
        }))
}

/// The stacked bar: each part's share, in its grey step. Each segment is keyed by its part, so it resizes in place
/// over `UI_LONG` when the numbers or the metric change.
fn render_stack(kind: &'static str, parts: &[(String, usize, f32)], palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(move || format!("resources-sheet-stack-{kind}"))
        .h(px(8.))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(palette.selected)
        .children(parts.iter().map(|(key, step, share)| {
            page_motion::segment(
                format!("resources-sheet-seg-{kind}-{key}"),
                *share,
                step_color(*step, palette),
            )
        }))
}

/// A sheet's small pill: quiet (no fill) or filled.
fn sheet_button(
    id: &'static str,
    icon: Lucide,
    label: &'static str,
    quiet: bool,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(26.))
        .px(px(10.))
        .gap(px(6.))
        .flex_none()
        .rounded_full()
        .when(!quiet, |button| button.bg(palette.selected))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if quiet { palette.muted } else { palette.foreground })
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(glyph(icon, palette.icon))
        .child(label)
}
