//! The Sessions tab (boards S1 and S2): the figures, the filter, find and sort, and every session that holds something
//! on this computer, with Stop and the ⋯ menu. The rules live in [`crate::session_list`].

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, Context, Entity, FontWeight, SharedString, Subscription, Window, anchored, deferred, div,
    point, px,
};
use gpui_kit::{AnimationExt as _, ElementId};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format::{ago_compact, disk_size};
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box, menu_divider, menu_item_hover, menu_row};
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens::radius;

use crate::leaving::{Entry, Leaving};
use crate::page::ResourcesPage;
use crate::page_motion;
use crate::selection::Selection;
use crate::session_list::{
    self, Figures, Filter, Inputs, Line, Measuring, Reading, Sort, State, memory_words as memory, percent,
};
use crate::status::{LoadStatus, StatusAction, TabCount, placeholder};
use crate::widgets::empty_state;

/// The footer under the list.
pub const FOOTER: &str =
    "A loaded session stops by itself after 30 idle minutes, or 6 hours while it keeps a background command.";

/// The list's columns (board S1): State, CPU, Memory, Worktree, Last active and the actions. The session takes the rest.
const STATE_W: f32 = 196.;
const CPU_W: f32 = 52.;
const MEMORY_W: f32 = 76.;
const WORKTREE_W: f32 = 72.;
const WHEN_W: f32 = 68.;
const ACTIONS_W: f32 = 108.;
const ROW_H: f32 = 48.;
/// The placeholders' widths in the number cells (board L1).
const CPU_BAR: f32 = 24.;
const MEMORY_BAR: f32 = 40.;
const WORKTREE_BAR: f32 = 36.;

/// The tab's own state: the filter, find, the sort and which menu is open.
#[derive(Default)]
pub struct SessionsUi {
    pub filter: Filter,
    pub sort: Sort,
    pub find: Option<Entity<InputState>>,
    pub find_text: String,
    pub sort_open: bool,
    /// The session whose ⋯ menu is open.
    pub menu: Option<String>,
    /// The rows picked for a bulk action (board S3).
    pub selection: Selection,
    /// The shown rows' ids, in order, as last drawn: a Shift-click ranges over them.
    pub shown: Vec<String>,
    /// Rows that left the list, drawn where they were while they fade and fold (board X1).
    pub leaving: Leaving<Line>,
    _find_changed: Option<Subscription>,
}

/// The status while the first sample is out (board L1).
pub const MEASURING: &str = "Measuring memory and CPU…";
/// The status once samples land.
pub const LIVE: &str = "Live · every 2 s";
/// The status off Linux, where Nexus has no process table to read (board L3).
pub const NOT_MEASURED: &str = "Memory and CPU not measured on this computer";
/// The status when reading the process table failed on Linux.
pub const READ_FAILED: &str = "Couldn't read memory and CPU";
/// The line under a figure that can't be measured off Linux.
pub const LINUX_ONLY: &str = "Nexus reads each process's use on Linux only.";
/// The line under a figure when reading failed on Linux.
pub const READ_FAILED_LINE: &str = "Nexus couldn't read this computer's processes.";

/// The placeholder rows drawn before the session list is read.
const WAITING_ROWS: usize = 3;

impl ResourcesPage {
    /// Where the sampler is: waiting for its first sample, sampling, or stopped by an error.
    pub(crate) fn measuring(&self, cx: &gpui_kit::App) -> Measuring {
        let sampling = self.sampling.read(cx);
        if sampling.error().is_some() || self.sampling_failed.is_some() {
            Measuring::Failed
        } else if sampling.latest().is_some() {
            Measuring::Live
        } else {
            Measuring::Waiting
        }
    }

    /// The Sessions tab's count in the tab row: nothing until the list is read.
    pub(crate) fn sessions_count(&self, _: &gpui_kit::App) -> TabCount {
        if !self.sessions_read {
            return TabCount::Hidden;
        }
        TabCount::Text(self.session_count().to_string().into())
    }

    /// The Sessions tab's status at the tab row's right end (boards L1 and L3).
    pub(crate) fn sessions_status(&self, cx: &gpui_kit::App) -> Option<LoadStatus> {
        Some(match self.measuring(cx) {
            Measuring::Waiting => LoadStatus::Working {
                text: MEASURING.into(),
                progress: None,
            },
            Measuring::Live => LoadStatus::Done {
                text: LIVE.into(),
                action: None,
            },
            Measuring::Failed if cfg!(target_os = "linux") => LoadStatus::Problem {
                text: READ_FAILED.into(),
                action: Some(("Try again".into(), StatusAction::RetrySessions)),
            },
            Measuring::Failed => LoadStatus::Problem {
                text: NOT_MEASURED.into(),
                action: None,
            },
        })
    }

    /// "Try again" in the Sessions tab's status: read the session list again. The sampler is not restarted yet.
    pub(crate) fn retry_sessions(&mut self, cx: &mut Context<Self>) {
        self.refresh_sessions(cx);
        cx.notify();
    }

    fn ensure_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions_ui.find.is_some() {
            return;
        }
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a session"));
        let changed = cx.subscribe(&find, |this, find, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sessions_ui.find_text = find.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.sessions_ui.find = Some(find);
        self.sessions_ui._find_changed = Some(changed);
    }

    /// Every listed session with its numbers, and the figures.
    pub(crate) fn session_lines(&self, cx: &gpui_kit::App) -> (Vec<Line>, Figures) {
        let measuring = self.measuring(cx);
        let sampling = self.sampling.read(cx);
        let latest = sampling.latest();
        let mut usage = latest
            .map(|latest| latest.sessions.as_ref().clone())
            .unwrap_or_default();
        // The rows and the computer's figure average the same samples, so they compare; memory is the latest.
        let cpu = sampling.history().recent_cpu();
        for (session, cpu) in cpu.iter().flat_map(|cpu| &cpu.sessions) {
            usage.entry(session.clone()).or_default().cpu = *cpu;
        }
        let disk = self.disk.read(cx);
        let worktrees: HashMap<String, Option<u64>> = disk
            .rows()
            .iter()
            .filter_map(|row| {
                Some((
                    row.listed.thread_id.clone()?,
                    row.size.as_ref().map(|size| size.total()),
                ))
            })
            .collect();
        let lines = session_list::lines(&Inputs {
            rows: &self.sessions,
            holds: &self.holds,
            usage: &usage,
            worktrees: &worktrees,
            disk_listed: disk.listed(),
            measuring,
        });
        let system = latest.map(|latest| latest.system.clone()).unwrap_or_default();
        let figures = session_list::figures(
            &self.sessions,
            &lines,
            u64::from(system.mem_total_mb),
            cpu.map(|cpu| cpu.computer),
            system.cpus,
        );
        (lines, figures)
    }

    /// A worktree's folder by its session.
    fn worktree_path(&self, id: &str, cx: &gpui_kit::App) -> Option<String> {
        self.disk
            .read(cx)
            .rows()
            .iter()
            .find(|row| row.listed.thread_id.as_deref() == Some(id))
            .map(|row| row.listed.path.clone())
    }

    pub(crate) fn render_sessions(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // "No sessions" only once the list is read: before that, the frame waits with placeholders (board L1).
        if self.sessions_read && self.session_count() == 0 {
            return empty_state(
                Lucide::Cpu,
                "No sessions hold anything here",
                "A session shows here while its agent runs or it keeps a worktree on this computer.",
                palette,
            )
            .into_any_element();
        }
        self.ensure_find(window, cx);
        let measuring = self.measuring(cx);
        let looks = Looks {
            measuring,
            read: self.sessions_read,
            linux: cfg!(target_os = "linux"),
        };
        if !self.sessions_read {
            let toolbar = self.render_toolbar(None, measuring, palette, cx).into_any_element();
            let list = self.render_waiting_list(palette, cx).into_any_element();
            return v_flex()
                .child(render_figures(Figures::default(), looks, palette))
                .child(toolbar)
                .child(list)
                .into_any_element();
        }
        let (lines, figures) = self.session_lines(cx);
        let counts = session_list::counts(&lines);
        let ui = &self.sessions_ui;
        let sort = session_list::sort_in_use(ui.sort, measuring);
        let shown = session_list::shown(lines, ui.filter, &ui.find_text, sort);
        self.sessions_ui.shown = shown.iter().map(|line| line.row.id.clone()).collect();
        // Prune against the shown rows, not every listed one: a row the filter or find hides drops out of the pick,
        // so the bar's count and its Stop and Archive cover only rows the person sees.
        let ui = &mut self.sessions_ui;
        let visible: Vec<&str> = ui.shown.iter().map(String::as_str).collect();
        ui.selection.keep_only(&visible);
        // A row that leaves while the view stays (it stopped holding anything, it was archived) fades and folds. A
        // new filter, find or sort redraws the list at once, as does the switch to the picked sort once numbers exist.
        let view = format!("{:?}|{:?}|{}", ui.filter, sort, ui.find_text);
        let keyed = shown.iter().map(|line| (line.row.id.clone(), line.clone())).collect();
        let now = cx.background_executor().now();
        if ui.leaving.update(&view, keyed, now, !cx.reduce_motion()) {
            page_motion::after_leave(cx);
        }
        let entries = self.sessions_ui.leaving.entries();
        let cores = figures.cores.max(1);
        let list = self.render_list(&entries, cores, sort, palette, cx).into_any_element();
        let toolbar = self
            .render_toolbar(Some(counts), measuring, palette, cx)
            .into_any_element();
        v_flex()
            .child(render_figures(figures, looks, palette))
            .child(toolbar)
            .child(list)
            .child(
                div()
                    .debug_selector(|| "resources-sessions-footer".into())
                    .pt(px(12.))
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(FOOTER),
            )
            .into_any_element()
    }

    /// The filter, find and sort. No counts (the list is not read yet) draws the segments without numbers.
    fn render_toolbar(
        &self,
        counts: Option<[usize; 4]>,
        measuring: Measuring,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ui = &self.sessions_ui;
        let counts = counts.map(|counts| counts.map(Some)).unwrap_or([None; 4]);
        let segments = Filter::ALL.into_iter().zip(counts).map(|(filter, n)| {
            let on = ui.filter == filter;
            h_flex()
                .id(SharedString::from(format!("resources-filter-{}", filter.label())))
                .debug_selector(move || format!("resources-filter-{}", filter.label()))
                .h(px(26.))
                .px(px(12.))
                .gap(px(6.))
                .rounded_full()
                .text_size(px(12.5))
                .cursor_pointer()
                .text_color(if on { palette.foreground } else { palette.muted })
                .when(on, |segment| {
                    segment.bg(palette.selected).font_weight(FontWeight::MEDIUM)
                })
                .when(!on, |segment| {
                    segment.hover(|style| style.text_color(palette.foreground))
                })
                .child(filter.label())
                .when_some(n, |segment, n| {
                    segment.child(
                        div()
                            .text_color(palette.faint)
                            .font_weight(FontWeight::NORMAL)
                            .child(n.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sessions_ui.filter = filter;
                    cx.notify();
                }))
        });
        h_flex()
            .gap(px(8.))
            .mb(px(12.))
            .child(
                h_flex()
                    .p(px(2.))
                    .gap(px(2.))
                    .border_1()
                    .border_color(palette.border)
                    .rounded_full()
                    .children(segments),
            )
            .child(div().flex_1())
            .when_some(ui.find.clone(), |bar, find| {
                bar.child(
                    h_flex()
                        .debug_selector(|| "resources-find".into())
                        .h(px(30.))
                        .w(px(200.))
                        .px(px(10.))
                        .gap(px(6.))
                        .border_1()
                        .border_color(palette.border)
                        .rounded(px(radius::CONTROL))
                        .text_size(px(12.5))
                        .child(glyph(Lucide::Search, palette.icon))
                        .child(div().flex_1().min_w(px(0.)).child(Input::new(&find).appearance(false))),
                )
            })
            .child(self.render_sort(measuring, palette, cx))
    }

    fn render_sort(&self, measuring: Measuring, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &self.sessions_ui;
        let open = ui.sort_open;
        // With no numbers on this computer, Memory and CPU read as the Worktree sort they fall back to.
        let picked = session_list::sort_in_use(ui.sort, measuring).unwrap_or(ui.sort);
        div()
            .relative()
            .child(
                h_flex()
                    .id("resources-sort")
                    .debug_selector(|| "resources-sort".into())
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(6.))
                    .border_1()
                    .border_color(palette.border)
                    .rounded_full()
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(format!("Sort: {}", picked.label()))
                    .child(glyph(Lucide::ChevronDown, palette.icon))
                    .menu_trigger(
                        open,
                        cx,
                        |this| this.sessions_ui.sort_open,
                        |this, _, cx| {
                            this.sessions_ui.sort_open = !this.sessions_ui.sort_open;
                            cx.notify();
                        },
                    ),
            )
            .when(open, |anchor| {
                let rows = Sort::ALL.into_iter().map(|sort| {
                    menu_row(
                        SharedString::from(format!("resources-sort-{}", sort.label())),
                        sort.label().into(),
                        None,
                        sort == picked,
                        palette,
                    )
                    .debug_selector(move || format!("resources-sort-{}", sort.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sessions_ui.sort = sort;
                        this.sessions_ui.sort_open = false;
                        cx.notify();
                    }))
                });
                anchor.child(drop_down(
                    menu_box("resources-sort-menu", 180., palette)
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.sessions_ui.sort_open = false;
                            cx.notify();
                        }))
                        .children(rows)
                        .into_any_element(),
                ))
            })
    }

    /// The list's frame before the session list is read: the header and a few placeholder rows (board L1).
    fn render_waiting_list(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = (0..WAITING_ROWS).map(|ix| {
            let cell = |width: f32, bar: f32| {
                h_flex()
                    .w(px(width))
                    .flex_none()
                    .justify_end()
                    .child(placeholder(bar, 8., palette))
            };
            h_flex()
                .debug_selector(move || format!("resources-session-waiting-{ix}"))
                .h(px(ROW_H))
                .px(px(12.))
                .gap(px(8.))
                .when(ix > 0, |row| row.border_t_1().border_color(palette.border))
                .child(div().w(px(crate::bulk::CHECK_W)).flex_none())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(6.))
                        .child(placeholder(160., 10., palette))
                        .child(placeholder(110., 8., palette)),
                )
                .child(h_flex().w(px(STATE_W)).flex_none().child(placeholder(72., 8., palette)))
                .child(cell(CPU_W, 24.))
                .child(cell(MEMORY_W, 40.))
                .child(cell(WORKTREE_W, 36.))
                .child(cell(WHEN_W, 28.))
                .child(div().w(px(ACTIONS_W)).flex_none())
        });
        v_flex()
            .debug_selector(|| "resources-sessions-list".into())
            .border_1()
            .border_color(palette.border)
            .rounded(px(radius::CONTROL))
            .overflow_hidden()
            .child(self.render_list_header(&[], None, palette, cx))
            .children(rows)
    }

    /// The column heads. `sorted` marks the sort in use; none marks nothing.
    fn render_list_header(
        &self,
        here: &[Line],
        sorted: Option<Sort>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let head = |label: &'static str, sort: Option<Sort>, width: Option<f32>| {
            let on = sort.is_some() && sort == sorted;
            h_flex()
                .when_some(width, |cell, width| cell.w(px(width)).flex_none().justify_end())
                .when(width.is_none(), |cell| cell.flex_1().min_w(px(0.)))
                .gap(px(2.))
                .text_color(if on { palette.foreground } else { palette.faint })
                .child(label)
                .when(on && sort != Some(Sort::Name), |cell| {
                    cell.child(glyph(Lucide::ArrowDown, palette.foreground).size(px(12.)))
                })
        };
        h_flex()
            .h(px(32.))
            .px(px(12.))
            .gap(px(8.))
            .text_size(px(12.))
            .border_b_1()
            .border_color(palette.border)
            .child(self.render_header_box(here, palette, cx))
            .child(head("Session", Some(Sort::Name), None))
            .child(
                div()
                    .w(px(STATE_W))
                    .flex_none()
                    .text_color(palette.faint)
                    .child("State"),
            )
            .child(head("CPU", Some(Sort::Cpu), Some(CPU_W)))
            .child(head("Memory", Some(Sort::Memory), Some(MEMORY_W)))
            .child(head("Worktree", Some(Sort::Worktree), Some(WORKTREE_W)))
            .child(head("Last active", Some(Sort::LastActive), Some(WHEN_W)))
            .child(div().w(px(ACTIONS_W)).flex_none())
    }

    fn render_list(
        &self,
        shown: &[Entry<Line>],
        cores: u32,
        sorted: Option<Sort>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let here: Vec<Line> = shown
            .iter()
            .filter_map(|entry| match entry {
                Entry::Here(line) => Some(line.clone()),
                Entry::Going(..) => None,
            })
            .collect();
        let header = self.render_list_header(&here, sorted, palette, cx).into_any_element();
        let rows: Vec<AnyElement> = if shown.is_empty() {
            vec![
                div()
                    .debug_selector(|| "resources-sessions-none".into())
                    .h(px(ROW_H))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(palette.faint)
                    .child("No session matches.")
                    .into_any_element(),
            ]
        } else {
            shown
                .iter()
                .enumerate()
                .map(|(ix, entry)| match entry {
                    Entry::Here(line) => self.render_row(ix, line, cores, false, palette, cx).into_any_element(),
                    Entry::Going(key, line) => page_motion::leave(
                        self.render_row(ix, line, cores, true, palette, cx),
                        ElementId::Name(format!("resources-session-leaving-{key}").into()),
                        ROW_H,
                    )
                    .into_any_element(),
                })
                .collect()
        };
        v_flex()
            .debug_selector(|| "resources-sessions-list".into())
            .border_1()
            .border_color(palette.border)
            .rounded(px(radius::CONTROL))
            .overflow_hidden()
            .child(header)
            .children(rows)
    }

    fn render_row(
        &self,
        ix: usize,
        line: &Line,
        cores: u32,
        going: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let id = line.row.id.clone();
        let num = |text: AnyElement, zero: bool, width: f32| {
            div()
                .w(px(width))
                .flex_none()
                .text_right()
                .text_size(px(12.5))
                .text_color(if zero { palette.faint } else { palette.foreground })
                .child(text)
        };
        // A live row's numbers wait with a placeholder until the first sample; a stopped row keeps its real 0. With no
        // numbers on this computer, both read "–" (boards L1 and L3).
        let wait = |what: &'static str, width: f32| {
            h_flex()
                .justify_end()
                .debug_selector({
                    let id = id.clone();
                    move || format!("resources-wait-{what}-{id}")
                })
                .child(placeholder(width, 8., palette))
        };
        let rss = line.usage.rss_mb;
        let cpu = line.usage.cpu / cores as f32;
        // Memory's first value fades in; later ones tick over `UI_LONG`, so a session that stops drains to nothing.
        let (memory_cell, cpu_cell) = match line.reading {
            Reading::Unknown => ("–".into_any_element(), "–".into_any_element()),
            reading => {
                let known = reading == Reading::Known;
                (
                    page_motion::tick_once_known(
                        format!("resources-memory-{id}"),
                        known.then_some(f64::from(rss)),
                        wait("memory", MEMORY_BAR),
                        |mb| memory(mb.round() as u64),
                    ),
                    if known {
                        percent(cpu).into_any_element()
                    } else {
                        wait("cpu", CPU_BAR).into_any_element()
                    },
                )
            }
        };
        let known = line.reading == Reading::Known;
        // The worktree waits while its size is measured, and reads "–" only when the session has none.
        let worktree_cell = match (line.worktree, line.worktree_waiting) {
            (Some(bytes), _) => disk_size(bytes).into_any_element(),
            (None, true) => wait("worktree", WORKTREE_BAR).into_any_element(),
            (None, false) => "–".into_any_element(),
        };
        let picked = self.sessions_ui.selection.has(&id);
        let picking = !self.sessions_ui.selection.is_empty();
        let when = if line.state == State::Working {
            "now".to_string()
        } else {
            let ms = (now_ms() - line.row.updated_at).max(0) as u64;
            ago_compact(std::time::Duration::from_millis(ms))
        };
        let selector = if going {
            format!("resources-session-leaving-{id}")
        } else {
            format!("resources-session-{id}")
        };
        h_flex()
            .id(("resources-session", ix))
            .debug_selector(move || selector.clone())
            .h(px(ROW_H))
            .px(px(12.))
            .gap(px(8.))
            .when(ix > 0, |row| row.border_t_1().border_color(palette.border))
            .group(SharedString::from(format!("resources-row-{id}")))
            .when(picked, |row| row.bg(palette.hover))
            .hover(|style| style.bg(palette.hover))
            .when(self.sheet.as_ref().is_some_and(|sheet| sheet.id == id), |row| {
                row.bg(palette.selected)
            })
            // With rows picked, a click on a row picks it too, as the sidebar's select mode. Otherwise it opens the
            // session's sheet.
            .when(!going, |row| {
                let id = id.clone();
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                        if picking {
                            this.pick(&id, event.modifiers().shift, cx);
                        } else {
                            this.open_sheet(&id, cx);
                        }
                    }))
            })
            .child(self.render_row_box(&id, picked, palette, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .truncate()
                            .text_color(palette.foreground)
                            .child(line.row.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(line.detail.clone()),
                    ),
            )
            .child(state_cell(
                &id,
                line.state,
                self.holds_read,
                cx.reduce_motion(),
                palette,
            ))
            .child(num(cpu_cell, !known || cpu.round() <= 0., CPU_W))
            .child(num(memory_cell, !known || rss == 0, MEMORY_W))
            .child(num(worktree_cell, line.worktree.is_none(), WORKTREE_W))
            .child(
                div()
                    .w(px(WHEN_W))
                    .flex_none()
                    .text_right()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(when),
            )
            .when(!going, |row| row.child(self.render_actions(line, palette, cx)))
            .when(going, |row| row.child(div().w(px(ACTIONS_W)).flex_none()))
    }

    fn render_actions(&self, line: &Line, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = line.row.id.clone();
        let open = self.sessions_ui.menu.as_deref() == Some(id.as_str());
        h_flex()
            .w(px(ACTIONS_W))
            .flex_none()
            .justify_end()
            .gap(px(2.))
            .when(line.state.live(), |acts| {
                let id = id.clone();
                acts.child(
                    pill(SharedString::from(format!("resources-stop-{id}")), "Stop", palette).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.host.stop(&id, cx);
                        },
                    )),
                )
            })
            // A stopped row whose worktree can go offers "Free disk" (S1). It asks first.
            .when(!line.state.live(), |acts| {
                let free = self.free_plan_for(&[id.as_str()], &[], cx);
                if free.is_empty() {
                    return acts;
                }
                acts.child(
                    pill(SharedString::from(format!("resources-free-{id}")), "Free disk", palette).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.ask_to_free(free.clone(), cx);
                        }),
                    ),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("resources-more-anchor-{id}")))
                    .relative()
                    // The ⋯ and its menu act on their own: a click there does not open the sheet.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id(SharedString::from(format!("resources-more-{id}")))
                            .debug_selector({
                                let id = id.clone();
                                move || format!("resources-more-{id}")
                            })
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(open, |button| button.bg(palette.selected))
                            .hover(|style| style.bg(palette.hover))
                            .child(glyph(Lucide::Ellipsis, palette.icon))
                            .menu_trigger(
                                open,
                                cx,
                                {
                                    let id = id.clone();
                                    move |this| this.sessions_ui.menu.as_deref() == Some(id.as_str())
                                },
                                {
                                    let id = id.clone();
                                    move |this, _, cx| {
                                        let shut = this.sessions_ui.menu.as_deref() == Some(id.as_str());
                                        this.sessions_ui.menu = (!shut).then(|| id.clone());
                                        cx.notify();
                                    }
                                },
                            ),
                    )
                    .when(open, |anchor| {
                        anchor.child(drop_down(self.render_row_menu(line, palette, cx)))
                    }),
            )
    }

    /// The ⋯ menu (board S2): open, show the worktree, Stop with what it ends, Archive.
    fn render_row_menu(&self, line: &Line, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = line.row.id.clone();
        let path = self.worktree_path(&id, cx);
        let item = |key: &'static str, icon: Lucide, label: &'static str, sub: Option<String>| {
            h_flex()
                .id(SharedString::from(format!("resources-menu-{key}")))
                .debug_selector(move || format!("resources-menu-{key}"))
                .w_full()
                .items_start()
                .px(px(8.))
                .py(px(6.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(div().pt(px(2.)).child(glyph(icon, palette.icon)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .child(div().text_size(px(13.5)).child(label))
                        .when_some(sub, |column, sub| {
                            column.child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(palette.muted)
                                    .child(sub),
                            )
                        }),
                )
        };
        let close = |this: &mut Self| this.sessions_ui.menu = None;
        let subsessions = crate::session_rules::below(&id, &self.sessions).len();
        let stop: Vec<String> = line.state.live().then(|| id.clone()).into_iter().collect();
        let free = self.free_plan_for(&[id.as_str()], &stop, cx);
        menu_box("resources-row-menu", 300., palette)
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                close(this);
                cx.notify();
            }))
            .child(
                item("open", Lucide::ExternalLink, "Open session", None).on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, window, cx| {
                        close(this);
                        this.host.open_session(&id, window, cx);
                    }
                })),
            )
            .when_some(path, |menu, path| {
                menu.child(
                    item("files", Lucide::Folder, "Show worktree in Files", None).on_click(cx.listener(
                        move |this, _, _, cx| {
                            close(this);
                            this.host.show_in_files(&path, cx);
                            cx.notify();
                        },
                    )),
                )
            })
            .when(line.state.live(), |menu| {
                let words = session_list::stop_words(subsessions, line.row.background, u64::from(line.usage.rss_mb));
                let id = id.clone();
                menu.child(menu_divider(palette))
                    .child(item("stop", Lucide::Square, "Stop", Some(words)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            close(this);
                            this.host.stop(&id, cx);
                            cx.notify();
                        },
                    )))
            })
            // "Stop and free disk…" (S2), or "Free disk…" once it stopped: the same confirmation as the Disk tab's.
            .when(!free.is_empty(), |menu| {
                let live = line.state.live();
                let label = if live { "Stop and free disk…" } else { "Free disk…" };
                let sub = format!(
                    "Also removes the {} worktree. The branch stays.",
                    disk_size(free.bytes())
                );
                menu.child(
                    item("free", Lucide::BrushCleaning, label, Some(sub)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            close(this);
                            this.ask_to_free(free.clone(), cx);
                        },
                    )),
                )
            })
            .when(!line.row.archived, |menu| {
                let id = id.clone();
                menu.child(menu_divider(palette))
                    .child(item("archive", Lucide::Archive, "Archive", None).on_click(cx.listener(
                        move |this, _, window, cx| {
                            close(this);
                            this.host.archive(&id, window, cx);
                            cx.notify();
                        },
                    )))
            })
            .into_any_element()
    }
}

/// What the figures can show yet.
#[derive(Clone, Copy)]
struct Looks {
    measuring: Measuring,
    /// The session list is read: "Agents working" can show.
    read: bool,
    linux: bool,
}

/// The three figures over the list, divided by hairlines (board S1). Before their numbers exist they wait with
/// placeholders (L1); with no numbers on this computer, Memory and CPU say so (L3).
fn render_figures(figures: Figures, looks: Looks, palette: Palette) -> impl IntoElement {
    let wait = |what: &'static str| {
        div()
            .debug_selector(move || format!("resources-figure-wait-{what}"))
            .h(px(28.))
            .flex()
            .items_center()
            .child(placeholder(64., 14., palette))
    };
    let not_measured = |what: &'static str| {
        div()
            .debug_selector(move || format!("resources-figure-unmeasured-{what}"))
            .text_color(palette.muted)
            .child("Not measured")
            .into_any_element()
    };
    let note = match (looks.measuring, looks.linux) {
        (Measuring::Failed, true) => Some(READ_FAILED_LINE),
        (Measuring::Failed, false) => Some(LINUX_ONLY),
        _ => None,
    };
    let live = looks.measuring == Measuring::Live;
    let fig = |first: bool,
               label: &'static str,
               value: AnyElement,
               small: String,
               meter: Vec<f32>,
               note: Option<&'static str>| {
        v_flex()
            .flex_1()
            .min_w(px(0.))
            .when(!first, |fig| fig.pl(px(20.)).border_l_1().border_color(palette.border))
            .pr(px(20.))
            .child(div().text_size(px(12.)).text_color(palette.faint).child(label))
            .child(
                h_flex()
                    .items_baseline()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(value),
                    )
                    .child(div().text_size(px(13.)).text_color(palette.muted).child(small)),
            )
            .when_some(note, |fig, note| {
                fig.child(
                    div()
                        .mt(px(2.))
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(note),
                )
            })
            .when(note.is_none(), |fig| {
                fig.child(
                    h_flex()
                        .mt(px(6.))
                        .h(px(4.))
                        .rounded(px(2.))
                        .overflow_hidden()
                        .bg(palette.selected)
                        // Each fill eases to its share over `UI_LONG` (board X1).
                        .children(meter.into_iter().enumerate().map(|(ix, share)| {
                            page_motion::share_width(
                                ElementId::Name(format!("resources-meter-{label}-{ix}").into()),
                                share,
                                div().flex_none().bg(if ix == 0 {
                                    palette.muted
                                } else {
                                    palette.icon.opacity(0.55)
                                }),
                            )
                        })),
                )
            })
    };
    let loaded_share = |n: usize| {
        if figures.loaded == 0 {
            0.
        } else {
            n as f32 / figures.loaded.max(1) as f32
        }
    };
    let idle = figures.loaded.saturating_sub(figures.working);
    // "Agents working" needs no sample: it shows once the list is read.
    let working = if looks.read {
        figures.working.to_string().into_any_element()
    } else {
        wait("working").into_any_element()
    };
    let memory_value = match looks.measuring {
        Measuring::Failed => not_measured("memory"),
        measuring => page_motion::tick_once_known(
            "resources-figure-memory",
            (measuring == Measuring::Live).then_some(figures.memory_mb as f64),
            wait("memory"),
            |mb| memory(mb.round() as u64),
        ),
    };
    let cpu_value = match (looks.measuring, figures.cpu) {
        (Measuring::Failed, _) => not_measured("cpu"),
        (Measuring::Live, None) => "–".into_any_element(),
        (measuring, cpu) => page_motion::tick_once_known(
            "resources-figure-cpu",
            cpu.filter(|_| measuring == Measuring::Live).map(f64::from),
            wait("cpu"),
            |cpu| percent(cpu as f32),
        ),
    };
    h_flex()
        .debug_selector(|| "resources-figures".into())
        .mb(px(20.))
        .child(fig(
            true,
            "Agents working",
            working,
            if looks.read {
                format!("of {} loaded", figures.loaded)
            } else {
                String::new()
            },
            if looks.read {
                vec![loaded_share(figures.working), loaded_share(idle)]
            } else {
                Vec::new()
            },
            None,
        ))
        .child(fig(
            false,
            "Memory used by sessions",
            memory_value,
            if live && figures.memory_total_mb > 0 {
                format!(
                    "{} of {}",
                    percent(figures.memory_share()),
                    memory(figures.memory_total_mb)
                )
            } else {
                String::new()
            },
            if live {
                vec![figures.memory_share() / 100.]
            } else {
                Vec::new()
            },
            note,
        ))
        .child(fig(
            false,
            "CPU used by sessions",
            cpu_value,
            if live { figures.cpu_caption() } else { String::new() },
            if live { figures.cpu_meter().to_vec() } else { Vec::new() },
            note,
        ))
}

/// The State column: the live mark and the words. Until the first idle-holds answer, "Loaded" is followed by a
/// placeholder where its reason will land (board L1).
fn state_cell(id: &str, state: State, holds_read: bool, still: bool, palette: Palette) -> impl IntoElement {
    let waits_for_hold = !holds_read && state == State::Loaded(None);
    h_flex()
        .w(px(STATE_W))
        .flex_none()
        .min_w(px(0.))
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(if state == State::Working {
            palette.foreground
        } else {
            palette.muted
        })
        .child(state_dot(format!("resources-dot-{id}"), state, still, palette))
        // New words fade in over `HOVER` (Working, then Loaded · idle 2m).
        .child(page_motion::swap(
            format!("resources-state-{id}"),
            &state.label(),
            div().truncate().child(state.label()),
        ))
        .when(waits_for_hold, |cell| {
            cell.child(
                div()
                    .debug_selector({
                        let id = id.to_string();
                        move || format!("resources-wait-hold-{id}")
                    })
                    .child(placeholder(56., 8., palette)),
            )
        })
}

/// The live mark: filled while working, a ring while loaded, a faint ring after. A working dot breathes over `PULSE`
/// (board X1); `still` (less motion) holds it.
pub(crate) fn state_dot(id: impl Into<SharedString>, state: State, still: bool, palette: Palette) -> AnyElement {
    let dot = div().size(px(7.)).flex_none().rounded(px(4.));
    match state {
        State::Working if !still => dot
            .bg(palette.strong)
            .with_animation(
                gpui_kit::ElementId::Name(id.into()),
                gpui_kit::Animation::new(motion::PULSE)
                    .repeat()
                    .with_max_fps(motion::LOOP_FPS)
                    .with_easing(gpui_kit::pulsating_between(0.62, 1.)),
                |dot, delta| dot.opacity(delta),
            )
            .into_any_element(),
        State::Working => dot.bg(palette.strong).into_any_element(),
        State::Loaded(_) => dot.border_1().border_color(palette.icon).into_any_element(),
        State::Stopped | State::Archived => dot.border_1().border_color(palette.border).into_any_element(),
    }
}

/// A small pill button (`.pill.sm`).
pub(crate) fn pill(id: SharedString, label: &'static str, palette: Palette) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .h(px(26.))
        .px(px(10.))
        .flex_none()
        .justify_center()
        .rounded_full()
        .bg(palette.selected)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .cursor_pointer()
        .hover(|style| style.bg(palette.thumb))
        .child(label)
}

/// A menu below its button, its right edge on the button's.
pub(crate) fn drop_down(menu: AnyElement) -> impl IntoElement {
    div().absolute().top_0().right_0().child(
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .offset(point(px(0.), px(34.)))
                .snap_to_window_with_margin(px(12.))
                .child(menu),
        )
        .with_priority(1),
    )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}
