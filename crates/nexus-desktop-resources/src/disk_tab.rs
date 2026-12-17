//! The Disk tab (boards D1 and D3): what Nexus keeps on this disk, what is safe to free now, and each worktree with
//! whether it can go. The numbers come from [`crate::disk_rules`]; what a confirmation does from [`crate::free_plan`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, Hsla, SharedString, Subscription, Window, div, px,
};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format::disk_size;
use nexus_desktop_ui::palette::Palette;

use crate::disk_rules::{self, DiskFilter, SafeToFree, WorktreeRow};
use crate::free_plan::{self, Plan, Which};
use crate::leaving::Leaving;
use crate::page::ResourcesPage;
use crate::page_motion;
use crate::status::{LoadStatus, TabCount, placeholder};
use crate::widgets::empty_state;

/// The tab's own state: the filter, find, the sort menu, the open ⋯ menu and the picked worktrees. The sort is the
/// scan's.
#[derive(Default)]
pub struct DiskUi {
    pub filter: DiskFilter,
    pub find: Option<Entity<InputState>>,
    /// The find field's text as typed.
    pub find_text: String,
    pub(crate) _find_changed: Option<Subscription>,
    /// How many worktrees each filter keeps, over every row (the find text does not change them).
    pub counts: [usize; 4],
    /// The shown rows' paths, in order, as last computed: the header box picks over them.
    pub shown: Vec<String>,
    pub sort_open: bool,
    /// The worktree, by path, whose ⋯ menu is open.
    pub menu: Option<String>,
    /// Worktrees picked to remove, by path.
    pub picked: BTreeSet<String>,
    /// Worktrees that left the list, drawn where they were while they fade and fold (board D3).
    pub leaving: Leaving<Rc<WorktreeRow>>,
    /// The scan's revision and the view `leaving` last took, so an unchanged list is not copied each frame.
    pub drawn: Option<(u64, String)>,
    /// A row is leaving until then: `leaving` updates each frame until it is gone.
    pub settle_until: Option<Instant>,
}

/// The five grey steps of the bar and legend: data, not decoration.
pub(crate) fn step_color(step: usize, palette: Palette) -> Hsla {
    let steps = [0.9, 0.62, 0.42, 0.28, 0.16];
    palette.foreground.opacity(steps[step.min(steps.len() - 1)])
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

impl ResourcesPage {
    /// The Disk tab's count in the tab row: a ring while it measures, the total once it stops growing.
    pub(crate) fn disk_count(&self, cx: &App) -> TabCount {
        let disk = self.disk.read(cx);
        disk_rules::tab_count(&disk.progress(), disk.breakdown().total())
    }

    /// The Disk tab's status at the tab row's right end.
    pub(crate) fn disk_status(&self, cx: &App) -> Option<LoadStatus> {
        Some(disk_rules::load_status(&self.disk.read(cx).progress(), Instant::now()))
    }

    /// "Measure again" and "Try again": forget the listed worktrees' sizes, then list and measure them again.
    pub(crate) fn measure_disk_again(&mut self, cx: &mut Context<Self>) {
        self.disk.read(cx).forget_sizes();
        self.freed = None;
        self.rescan(cx);
    }

    /// What is safe to free now, from the rows measured so far.
    pub(crate) fn safe_to_free(&self, cx: &App) -> SafeToFree {
        self.disk.read(cx).safe().clone()
    }

    /// "Free disk…" for sessions: remove the worktree of each that can go, stopping those in `stop` first.
    pub(crate) fn free_plan_for(&self, ids: &[&str], stop: &[String], cx: &App) -> Plan {
        let disk = self.disk.read(cx);
        let mut seen = BTreeSet::new();
        let rows: Vec<&WorktreeRow> = ids
            .iter()
            .filter(|id| seen.insert(**id))
            .filter_map(|id| disk.row_for_session(id))
            .collect();
        free_plan::remove(&rows, stop)
    }

    /// The plan for "Free 33.8 GB…" or one suggestion.
    fn suggestion_plan(&self, which: Option<Which>, cx: &App) -> Plan {
        let disk = self.disk.read(cx);
        free_plan::suggestions(disk.rows(), disk.safe(), which)
    }

    fn ensure_disk_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disk_ui.find.is_some() {
            return;
        }
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a worktree"));
        let changed = cx.subscribe(&find, |this, find, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.disk_ui.find_text = find.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.disk_ui.find = Some(find);
        self.disk_ui._find_changed = Some(changed);
    }

    /// ✕ in the field, Esc, or "Show all worktrees": empty the find field.
    pub(crate) fn clear_disk_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disk_ui.find_text.clear();
        if let Some(find) = self.disk_ui.find.clone() {
            find.update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    /// A filter segment: show only what it keeps.
    pub(crate) fn set_disk_filter(&mut self, filter: DiskFilter, cx: &mut Context<Self>) {
        self.disk_ui.filter = filter;
        cx.notify();
    }

    pub(crate) fn render_disk(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_disk_find(window, cx);
        let disk = self.disk.read(cx);
        if !disk.listed() {
            // The tab's frame, with faint bars where the numbers will land (board DL0). The toolbar already works, its
            // segments without numbers (board T6).
            let toolbar = self.render_disk_toolbar(None, palette, cx).into_any_element();
            return v_flex()
                .debug_selector(|| "resources-disk-loading".into())
                .gap(px(28.))
                .child(breakdown_frame(palette))
                .child(crate::disk_list::worktrees_frame(toolbar, palette))
                .into_any_element();
        }
        if disk.rows().is_empty() {
            return empty_state(
                Lucide::HardDrive,
                "No worktrees on this computer",
                "Sessions that work in a worktree keep it here until it is removed.",
                palette,
            )
            .into_any_element();
        }
        let disk = self.disk.read(cx);
        // A removed worktree fades and folds; a new sort, filter or find redraws the list at once. While measuring, the
        // order holds. The list is handed over only when it changed, or while a row is still leaving.
        let ui = &self.disk_ui;
        let view = format!("{:?}|{:?}|{}", disk.sort(), ui.filter, ui.find_text);
        let key = (disk.revision(), view);
        let now = cx.background_executor().now();
        if self.disk_ui.drawn.as_ref() != Some(&key) || self.disk_ui.settle_until.is_some() {
            let find = self.disk_ui.find_text.trim().to_lowercase();
            let filter = self.disk_ui.filter;
            let titles: HashMap<&str, &str> = self
                .sessions
                .iter()
                .map(|session| (session.id.as_str(), session.title.as_str()))
                .collect();
            let keyed: Vec<(String, Rc<WorktreeRow>)> = disk
                .sorted()
                .iter()
                .filter(|(_, row)| {
                    let title = row.listed.thread_id.as_deref().and_then(|id| titles.get(id).copied());
                    filter.keeps(row) && disk_rules::matches(row, title, &find)
                })
                .cloned()
                .collect();
            let ui = &mut self.disk_ui;
            ui.counts = disk_rules::filter_counts(disk.rows());
            ui.shown = keyed.iter().map(|(path, _)| path.clone()).collect();
            // A pick the filter or find hides drops out, so Remove never takes a row the person can't see.
            let shown: HashSet<&str> = ui.shown.iter().map(String::as_str).collect();
            ui.picked.retain(|path| shown.contains(path.as_str()));
            if ui.leaving.update(&key.1, keyed, now, !cx.reduce_motion()) {
                self.disk_ui.settle_until = Some(now + crate::leaving::leave_time());
                page_motion::after_leave(cx);
            } else if self.disk_ui.settle_until.is_some_and(|until| now >= until) {
                self.disk_ui.settle_until = None;
            }
            self.disk_ui.drawn = Some(key);
        }
        let worktrees = self.render_worktrees(palette, cx).into_any_element();
        v_flex()
            .debug_selector(|| "resources-disk".into())
            .gap(px(28.))
            .child(self.render_breakdown(palette, cx))
            .child(self.render_safe(palette, cx))
            .child(worktrees)
            .child(
                h_flex()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("Automatic cleanup removes merged and archived worktrees.")
                    .child(
                        div()
                            .id("resources-disk-settings")
                            .debug_selector(|| "resources-disk-settings".into())
                            .text_color(palette.muted)
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette.foreground))
                            .child("Change in Settings › Projects & worktrees")
                            .on_click(cx.listener(|this, _, window, cx| this.host.open_worktree_settings(window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_breakdown(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let disk = self.disk.read(cx);
        let breakdown = disk.breakdown();
        let total = breakdown.total();
        // Rows with no size yet: the total is "so far", and the bar ends in a faint segment for them (board DL1).
        let progress = disk.progress();
        let unmeasured = progress.listed - progress.sized;
        let lead = if unmeasured > 0 { "so far" } else { "used by Nexus" };
        let caption = match disk.folders().free {
            Some(free) => format!("{lead} · {} free on this disk", disk_size(free)),
            None => lead.to_string(),
        };
        // The measured parts share the bar as the measured rows share the list.
        let known = if unmeasured > 0 && progress.listed > 0 {
            progress.sized as f32 / progress.listed as f32
        } else {
            1.
        };
        let parts = breakdown.parts();
        v_flex()
            .debug_selector(|| "resources-disk-breakdown".into())
            .gap(px(12.))
            .child(
                h_flex()
                    .items_baseline()
                    .gap(px(8.))
                    // The total ticks over `UI_LONG` as worktrees go (board D3).
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(page_motion::tick("resources-disk-total", total as f64, |bytes| {
                                disk_size(bytes.max(0.) as u64)
                            })),
                    )
                    .child(div().text_size(px(12.5)).text_color(palette.muted).child(caption)),
            )
            .child(
                // Each part's segment resizes in place, keyed by the part.
                h_flex()
                    .h(px(10.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(palette.selected)
                    .children(parts.iter().enumerate().map(|(step, (label, bytes))| {
                        page_motion::segment(
                            format!("resources-disk-part-{label}"),
                            known * *bytes as f32 / total.max(1) as f32,
                            step_color(step, palette),
                        )
                    }))
                    .when(unmeasured > 0, |bar| {
                        bar.child(
                            div()
                                .debug_selector(|| "resources-disk-part-unmeasured".into())
                                .flex_1()
                                .h_full()
                                .bg(palette.selected),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x(px(20.))
                    .gap_y(px(6.))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .children(parts.iter().enumerate().map(|(step, (label, bytes))| {
                        h_flex()
                            .gap(px(6.))
                            .child(div().size(px(10.)).rounded(px(3.)).bg(step_color(step, palette)))
                            .child(*label)
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.foreground)
                                    .child(page_motion::tick(
                                        ElementId::Name(format!("resources-disk-legend-{label}").into()),
                                        *bytes as f64,
                                        |bytes| disk_size(bytes.max(0.) as u64),
                                    )),
                            )
                    }))
                    .when(unmeasured > 0, |legend| {
                        legend.child(
                            h_flex()
                                .debug_selector(|| "resources-disk-legend-unmeasured".into())
                                .gap(px(6.))
                                .child(placeholder(10., 10., palette).rounded(px(3.)))
                                .child("Not measured yet")
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(palette.foreground)
                                        .child(unmeasured.to_string()),
                                ),
                        )
                    }),
            )
    }

    /// "Safe to free now": the primary "Free 33.8 GB…", then each suggestion with its own button. After a run, board
    /// D3's line stands where the suggestions were.
    fn render_safe(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let safe = self.safe_to_free(cx);
        let bytes = safe.bytes();
        // Until every row is measured and checked, what was found shows, but nothing frees (board DL1).
        let ready = safe.ready();
        let head = section_head(
            "Safe to free now",
            "Nothing here loses work: no uncommitted changes, no unpushed commits, no running agent.",
            palette,
        )
        .when(bytes > 0, |head| {
            head.child(
                pill(
                    "resources-free-all",
                    format!("Free {}…", disk_size(bytes)),
                    true,
                    palette,
                )
                .when(!ready, disabled)
                .when(ready, |pill| {
                    pill.on_click(cx.listener(|this, _, _, cx| {
                        let plan = this.suggestion_plan(None, cx);
                        this.ask_to_free(plan, cx);
                    }))
                }),
            )
        });
        let pending = safe
            .pending_line()
            .map(|line| pending_line(line, palette).into_any_element());
        let body = if let Some(freed) = self.freed {
            quiet_line(
                "resources-freed",
                free_plan::after_line(freed.bytes, freed.skipped, &safe),
                palette,
            )
            .into_any_element()
        } else if safe.is_empty() && pending.is_some() {
            // The pending line below says it all.
            div().into_any_element()
        } else if safe.is_empty() {
            quiet_line("resources-free-none", "Nothing is safe to free now.".into(), palette).into_any_element()
        } else {
            let mut list = v_flex()
                .border_1()
                .border_color(palette.border)
                .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL));
            let rows = [
                (
                    Which::IdleOutput,
                    &safe.idle_output,
                    Lucide::BrushCleaning,
                    format!("Build output in {} idle worktrees", safe.idle_output.paths.len()),
                    format!(
                        "Untouched for {} days. The next build makes it again.",
                        disk_rules::IDLE_OUTPUT_DAYS
                    ),
                    "Clear",
                ),
                (
                    Which::Archived,
                    &safe.archived,
                    Lucide::Archive,
                    format!("Worktrees of {} archived sessions", safe.archived.paths.len()),
                    "Each branch stays, so a session can be opened again.".to_string(),
                    "Remove…",
                ),
                (
                    Which::Orphans,
                    &safe.orphans,
                    Lucide::Folder,
                    format!("{} worktrees with no session", safe.orphans.paths.len()),
                    "Left behind by deleted or moved sessions.".to_string(),
                    "Remove…",
                ),
            ];
            for (ix, (which, suggestion, icon, title, detail, action)) in rows.into_iter().enumerate() {
                if suggestion.is_empty() {
                    continue;
                }
                let key = format!("{which:?}").to_lowercase();
                list = list.child(
                    h_flex()
                        .debug_selector({
                            let key = key.clone();
                            move || format!("resources-suggest-{key}")
                        })
                        .min_h(px(56.))
                        .px(px(14.))
                        .gap(px(12.))
                        .when(ix > 0, |row| row.border_t_1().border_color(palette.border))
                        .child(glyph(icon, palette.icon))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .child(div().text_size(px(13.)).child(title))
                                .child(div().text_size(px(12.)).text_color(palette.faint).child(detail)),
                        )
                        .child(div().text_size(px(12.5)).child(disk_size(suggestion.bytes)))
                        .child(
                            pill(
                                format!("resources-suggest-{key}-go"),
                                action.to_string(),
                                false,
                                palette,
                            )
                            .when(!ready, disabled)
                            .when(ready, |pill| {
                                pill.on_click(cx.listener(move |this, _, _, cx| {
                                    let plan = this.suggestion_plan(Some(which), cx);
                                    // Clearing build output loses nothing and keeps each worktree: it runs at once.
                                    if which == Which::IdleOutput {
                                        this.ask_to_free(plan, cx);
                                        this.run_free(cx);
                                    } else {
                                        this.ask_to_free(plan, cx);
                                    }
                                }))
                            }),
                        ),
                );
            }
            list.into_any_element()
        };
        v_flex()
            .gap(px(12.))
            .child(head)
            .child(body)
            .when(self.freed.is_none(), |section| section.children(pending))
    }
}

/// A pill that waits: faint, and no click.
fn disabled(pill: gpui_kit::Stateful<gpui_kit::Div>) -> gpui_kit::Stateful<gpui_kit::Div> {
    pill.opacity(0.4).cursor_default()
}

/// "Checking 3 more worktrees. Free waits until every check ends."
fn pending_line(text: String, palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(|| "resources-free-pending".into())
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(palette.muted)
        .child(crate::status::progress_ring(None, palette))
        .child(text)
}

/// The breakdown's frame before the list lands: a faint total, bar and legend (board DL0).
fn breakdown_frame(palette: Palette) -> impl IntoElement {
    v_flex()
        .gap(px(12.))
        .child(
            h_flex()
                .items_end()
                .gap(px(8.))
                .child(placeholder(112., 24., palette))
                .child(placeholder(180., 12., palette)),
        )
        .child(div().h(px(10.)).rounded(px(5.)).bg(palette.selected))
        .child(
            h_flex()
                .gap(px(20.))
                .children([96., 132., 88., 112.].map(|width| placeholder(width, 12., palette))),
        )
}

/// A section's head: its name, a quiet line, and room for buttons on the right.
pub(crate) fn section_head(title: &'static str, detail: impl Into<SharedString>, palette: Palette) -> gpui_kit::Div {
    h_flex()
        .gap(px(12.))
        .child(
            div()
                .flex_none()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(palette.faint)
                .child(detail.into()),
        )
}

fn quiet_line(id: &'static str, text: String, palette: Palette) -> impl IntoElement {
    h_flex()
        .debug_selector(move || id.to_string())
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(palette.muted)
        .child(glyph(Lucide::Check, palette.icon))
        .child(text)
}

/// A small pill: the page's one primary is filled, the rest are outlined.
pub(crate) fn pill(
    id: impl Into<SharedString>,
    label: String,
    primary: bool,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let id: SharedString = id.into();
    let selector = id.to_string();
    h_flex()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .rounded_full()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(primary, |pill| {
            pill.bg(palette.primary).text_color(palette.primary_foreground)
        })
        .when(!primary, |pill| {
            pill.border_1()
                .border_color(palette.border)
                .hover(|style| style.bg(palette.hover))
        })
        .child(label)
}
