//! The Disk tab's worktree list (board D1): each worktree, its session, its size and build output, and whether it can
//! go, with the reason. A row that can go has a box to pick it; one that can't has a dashed box. Its ⋯ menu shows the
//! folder, clears the build output or removes the worktree.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, ElementId, FontWeight, SharedString, div, px};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::format::{ago_compact, disk_size};
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_box, menu_row};
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens::radius;
use nexus_workbench::cleanup::{CanGo, Listed};

use crate::bulk::check_box;
use crate::disk_rules::{self, DiskFilter, DiskSort, WorktreeRow};
use crate::disk_tab::{now_ms, pill, section_head};
use crate::free_plan;
use crate::leaving::Entry;
use crate::page::ResourcesPage;
use crate::page_motion;
use crate::selection::HeaderBox;
use crate::session_list::State;
use crate::sessions_tab::{drop_down, state_dot};
use crate::status::placeholder;
use crate::widgets;

const CHECK_W: f32 = 28.;
const SESSION_W: f32 = 220.;
const SIZE_W: f32 = 76.;
const OUTPUT_W: f32 = 92.;
const CAN_GO_W: f32 = 200.;
const MORE_W: f32 = 32.;
const ROW_H: f32 = 48.;

/// A worktree's path with the home folder as `~`.
pub fn short_path(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => format!("~{}", &path[home.len()..]),
        _ => path.to_string(),
    }
}

/// A row's second line: its folder, and under the Last active sort, how long ago it was active (board T5). `now` is
/// ms since the epoch; None leaves the time out.
pub fn path_line(listed: &Listed, now: Option<i64>) -> String {
    let path = short_path(&listed.path);
    match (now, listed.updated_at) {
        (Some(now), Some(at)) => {
            let ago = ago_compact(std::time::Duration::from_millis((now - at).max(0) as u64));
            format!("{path} · {ago}")
        }
        _ => path,
    }
}

/// The list's column titles. `check` fills the box column (the header box); `sorted` marks the sorted number column.
fn header(check: Option<AnyElement>, sorted: Option<DiskSort>, palette: Palette) -> gpui_kit::Div {
    let title = |label: &'static str, width: f32, sort: DiskSort| {
        let on = sorted == Some(sort);
        h_flex()
            .w(px(width))
            .flex_none()
            .justify_end()
            .gap(px(2.))
            .when(on, |cell| cell.text_color(palette.foreground))
            .child(label)
            .when(on, |cell| {
                cell.child(glyph(Lucide::ArrowDown, palette.foreground).size(px(12.)))
            })
    };
    h_flex()
        .h(px(32.))
        .px(px(12.))
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .border_b_1()
        .border_color(palette.border)
        .child(div().w(px(CHECK_W)).flex_none().children(check))
        .child(div().flex_1().min_w(px(0.)).child("Worktree"))
        .child(div().w(px(SESSION_W)).flex_none().child("Session"))
        .child(title("Size", SIZE_W, DiskSort::Size))
        .child(title("Build output", OUTPUT_W, DiskSort::BuildOutput))
        .child(div().w(px(CAN_GO_W)).flex_none().pl(px(16.)).child("Can go?"))
        .child(div().w(px(MORE_W)).flex_none())
}

/// What the "No worktrees match" line says under a filter and a find text (board T4).
pub fn no_match_line(filter: DiskFilter, find: &str) -> String {
    let find = find.trim();
    let what = match filter {
        DiskFilter::All => "Nothing",
        DiskFilter::CanGo => "Nothing that can go",
        DiskFilter::Kept => "Nothing kept",
        DiskFilter::NoSession => "Nothing with no session",
    };
    if find.is_empty() {
        format!("{what} is here right now.")
    } else {
        format!("{what} matches “{find}”.")
    }
}

/// A number's cell while it is measured: a faint bar at its right edge.
fn waiting_cell(width: f32, bar: f32, palette: Palette) -> gpui_kit::Div {
    h_flex()
        .w(px(width))
        .flex_none()
        .justify_end()
        .child(placeholder(bar, 10., palette))
}

/// The list's frame before the worktrees are listed: its head, the toolbar, its column titles and four faint rows
/// (boards DL0 and T6).
pub(crate) fn worktrees_frame(toolbar: AnyElement, palette: Palette) -> impl IntoElement {
    let row = |ix: usize| {
        h_flex()
            .min_h(px(ROW_H))
            .px(px(12.))
            .gap(px(8.))
            .when(ix > 0, |line| line.border_t_1().border_color(palette.border))
            .child(div().w(px(CHECK_W)).flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .child(placeholder(160., 10., palette))
                    .child(placeholder(220., 8., palette)),
            )
            .child(
                div()
                    .w(px(SESSION_W))
                    .flex_none()
                    .child(placeholder(120., 10., palette)),
            )
            .child(waiting_cell(SIZE_W, 44., palette))
            .child(waiting_cell(OUTPUT_W, 44., palette))
            .child(
                div()
                    .w(px(CAN_GO_W))
                    .flex_none()
                    .pl(px(16.))
                    .child(placeholder(120., 10., palette)),
            )
            .child(div().w(px(MORE_W)).flex_none())
    };
    v_flex()
        .gap(px(12.))
        .child(section_head("Worktrees", "", palette))
        .child(
            v_flex().child(toolbar).child(
                v_flex()
                    .debug_selector(|| "resources-worktrees-frame".into())
                    .border_1()
                    .border_color(palette.border)
                    .rounded(px(radius::CONTROL))
                    .child(header(None, None, palette))
                    .children((0..4).map(row)),
            ),
        )
}

/// The Can go? cell's icon: what keeps it, or a check.
fn can_go_icon(can_go: CanGo) -> Lucide {
    match can_go {
        CanGo::InUse => Lucide::Play,
        CanGo::Uncommitted { .. } => Lucide::Lock,
        CanGo::Unpushed { .. } => Lucide::Upload,
        _ => Lucide::Check,
    }
}

impl ResourcesPage {
    pub(crate) fn render_worktrees(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let disk = self.disk.read(cx);
        let rows = disk.rows();
        let breakdown = disk.breakdown();
        let sort = disk.sort();
        // The count moved to the All segment; the head keeps the sizes (board T1).
        let detail = format!(
            "{}, plus {} of build output",
            disk_size(breakdown.worktrees),
            disk_size(breakdown.build_output)
        );
        let picked: Vec<&WorktreeRow> = rows
            .iter()
            .filter(|row| self.disk_ui.picked.contains(&row.listed.path))
            .collect();
        let remove = free_plan::remove(&picked, &[]);
        let picked = picked.len();
        let head = section_head("Worktrees", detail, palette).when(!remove.is_empty(), |head| {
            head.child(
                pill("resources-remove-picked", format!("Remove {picked}…"), false, palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.disk_ui.picked.clear();
                        this.ask_to_free(remove.clone(), cx);
                    },
                )),
            )
        });
        let entries = self.disk_ui.leaving.entries();
        // The header box picks the shown rows that can go (board T2); with none, it hides.
        let removable: Vec<String> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Here(row) if row.removable() => Some(row.listed.path.clone()),
                _ => None,
            })
            .collect();
        let check = (!removable.is_empty()).then(|| self.render_disk_header_box(removable, palette, cx));
        let sorted = matches!(sort, DiskSort::Size | DiskSort::BuildOutput).then_some(sort);
        let empty = entries.is_empty();
        let list = v_flex()
            .debug_selector(|| "resources-worktrees".into())
            .border_1()
            .border_color(palette.border)
            .rounded(px(radius::CONTROL))
            .child(header(check, sorted, palette))
            .children(entries.into_iter().enumerate().map(|(ix, entry)| {
                match entry {
                    Entry::Here(row) => self.render_worktree(ix, &row, false, palette, cx).into_any_element(),
                    Entry::Going(key, row) => page_motion::leave(
                        self.render_worktree(ix, &row, true, palette, cx),
                        ElementId::Name(format!("resources-wt-leaving-{key}").into()),
                        ROW_H,
                    )
                    .into_any_element(),
                }
            }))
            .when(empty, |list| list.child(self.render_no_match(palette, cx)));
        let toolbar = self
            .render_disk_toolbar(Some(self.disk_ui.counts), palette, cx)
            .into_any_element();
        v_flex()
            .gap(px(12.))
            .child(head)
            .child(v_flex().child(toolbar).child(list))
    }

    /// The filter, find and sort, drawn by the Sessions tab's widgets (board T1). No counts draws the segments
    /// without numbers, before the list is read (board T6).
    pub(crate) fn render_disk_toolbar(
        &self,
        counts: Option<[usize; 4]>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ui = &self.disk_ui;
        let counts = counts.map(|counts| counts.map(Some)).unwrap_or([None; 4]);
        let segments = DiskFilter::ALL.into_iter().zip(counts).map(|(filter, n)| {
            let id = format!("resources-disk-filter-{}", filter.label());
            widgets::segment(id, filter.label(), n, ui.filter == filter, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.set_disk_filter(filter, cx)))
        });
        let clear = (!ui.find_text.is_empty()).then(|| {
            widgets::clear_button("resources-disk-find-clear", palette)
                .on_click(cx.listener(|this, _, window, cx| this.clear_disk_find(window, cx)))
        });
        h_flex()
            .gap(px(8.))
            .mb(px(12.))
            .child(widgets::segments(palette, segments))
            .child(div().flex_1())
            .when_some(ui.find.as_ref(), |bar, find| {
                bar.child(widgets::find_field("resources-disk-find", find, clear, palette))
            })
            .child(self.render_disk_sort(palette, cx))
    }

    /// The box over the box column: picks every shown row that can go, or none when all are picked.
    fn render_disk_header_box(&self, removable: Vec<String>, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let picked = removable
            .iter()
            .filter(|path| self.disk_ui.picked.contains(*path))
            .count();
        let state = match picked {
            0 => HeaderBox::None,
            n if n == removable.len() => HeaderBox::All,
            _ => HeaderBox::Mixed,
        };
        check_box("resources-wt-check-all", state, palette)
            .on_click(cx.listener(move |this, _, _, cx| {
                let picked = &mut this.disk_ui.picked;
                if state == HeaderBox::All {
                    for path in &removable {
                        picked.remove(path);
                    }
                } else {
                    picked.extend(removable.iter().cloned());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// Nothing shown under the filter and find: one line in the list's frame, and a button back to every worktree
    /// (board T4).
    fn render_no_match(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .debug_selector(|| "resources-wt-no-match".into())
            .h(px(132.))
            .items_center()
            .justify_center()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .child("No worktrees match"),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(no_match_line(self.disk_ui.filter, &self.disk_ui.find_text)),
            )
            .child(div().pt(px(8.)).child(
                pill("resources-wt-show-all", "Show all worktrees".into(), false, palette).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.disk_ui.filter = DiskFilter::All;
                        this.clear_disk_find(window, cx);
                    },
                )),
            ))
    }

    fn render_disk_sort(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.disk_ui.sort_open;
        let picked = self.disk.read(cx).sort();
        div()
            .relative()
            .flex_none()
            .child(
                widgets::sort_pill("resources-disk-sort", picked.label(), palette).menu_trigger(
                    open,
                    cx,
                    |this| this.disk_ui.sort_open,
                    |this, _, cx| {
                        this.disk_ui.sort_open = !this.disk_ui.sort_open;
                        cx.notify();
                    },
                ),
            )
            .when(open, |anchor| {
                let rows = DiskSort::ALL.into_iter().map(|sort| {
                    let key = sort.label().replace(' ', "-").to_lowercase();
                    menu_row(
                        SharedString::from(format!("resources-disk-sort-{key}")),
                        sort.label().into(),
                        None,
                        sort == picked,
                        palette,
                    )
                    .debug_selector(move || format!("resources-disk-sort-{key}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.disk.update(cx, |disk, _| disk.set_sort(sort));
                        this.disk_ui.sort_open = false;
                        cx.notify();
                    }))
                });
                anchor.child(drop_down(
                    menu_box("resources-disk-sort-menu", 180., palette)
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.disk_ui.sort_open = false;
                            cx.notify();
                        }))
                        .children(rows)
                        .into_any_element(),
                ))
            })
    }

    fn render_worktree(
        &self,
        ix: usize,
        row: &WorktreeRow,
        going: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let path = row.listed.path.clone();
        let picked = self.disk_ui.picked.contains(&path);
        let session = row
            .listed
            .thread_id
            .as_ref()
            .and_then(|id| self.sessions.iter().find(|each| &each.id == id));
        let state = session.map(|session| State::of(session, &self.holds));
        let still = cx.reduce_motion();
        let last_active = self.disk.read(cx).sort() == DiskSort::LastActive;
        let title = session
            .map(|session| session.title.clone())
            .or_else(|| row.listed.title.clone());
        let box_cell = if going {
            div().size(px(16.)).into_any_element()
        } else if row.removable() {
            let path = path.clone();
            check_box(
                SharedString::from(format!("resources-wt-check-{path}")),
                if picked { HeaderBox::All } else { HeaderBox::None },
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let picked = &mut this.disk_ui.picked;
                if !picked.remove(&path) {
                    picked.insert(path.clone());
                }
                cx.notify();
            }))
            .into_any_element()
        } else {
            // It can't go: a dashed box, not a checkbox.
            div()
                .size(px(16.))
                .rounded(px(5.))
                .border_1()
                .border_dashed()
                .border_color(palette.border)
                .into_any_element()
        };
        let num = |text: String, width: f32, faint: bool| {
            div()
                .w(px(width))
                .flex_none()
                .text_right()
                .text_size(px(12.5))
                .text_color(if faint { palette.faint } else { palette.foreground })
                .child(text)
        };
        let (size, output) = match &row.size {
            Some(size) => (
                num(disk_size(size.total()), SIZE_W, false),
                num(disk_size(size.output_total()), OUTPUT_W, size.output_total() == 0),
            ),
            None => (waiting_cell(SIZE_W, 44., palette), waiting_cell(OUTPUT_W, 44., palette)),
        };
        let selector = if going {
            format!("resources-wt-leaving-{path}")
        } else {
            format!("resources-wt-{path}")
        };
        h_flex()
            .debug_selector(move || selector.clone())
            .min_h(px(ROW_H))
            .px(px(12.))
            .gap(px(8.))
            .when(ix > 0, |line| line.border_t_1().border_color(palette.border))
            .when(picked, |line| line.bg(palette.hover))
            .child(div().w(px(CHECK_W)).flex_none().child(box_cell))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_family("monospace")
                            .child(disk_rules::name(row)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(path_line(&row.listed, last_active.then(now_ms))),
                    ),
            )
            .child(
                h_flex()
                    .w(px(SESSION_W))
                    .flex_none()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .when_some(state, |cell, state| {
                        cell.child(state_dot(format!("resources-wt-dot-{path}"), state, still, palette))
                    })
                    .child(div().truncate().child(title.unwrap_or_else(|| "No session".into()))),
            )
            .child(size)
            .child(output)
            .child(
                h_flex()
                    .w(px(CAN_GO_W))
                    .flex_none()
                    .min_w(px(0.))
                    .pl(px(16.))
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .when_some(row.can_go, |cell, can_go| {
                        cell.child(glyph(can_go_icon(can_go), palette.icon))
                            .child(div().truncate().child(can_go.reason()))
                    })
                    .when(row.can_go.is_none(), |cell| cell.child(placeholder(120., 10., palette))),
            )
            .when(!going, |line| line.child(self.render_worktree_more(row, palette, cx)))
            .when(going, |line| line.child(div().w(px(MORE_W)).flex_none()))
    }

    fn render_worktree_more(&self, row: &WorktreeRow, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let path = row.listed.path.clone();
        let open = self.disk_ui.menu.as_deref() == Some(path.as_str());
        let output = row.size.as_ref().map_or(0, |size| size.output_total());
        let removable = row.removable();
        let remove = free_plan::remove(&[row], &[]);
        div()
            .w(px(MORE_W))
            .flex_none()
            .relative()
            .child(
                div()
                    .id(SharedString::from(format!("resources-wt-more-{path}")))
                    .debug_selector({
                        let path = path.clone();
                        move || format!("resources-wt-more-{path}")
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
                            let path = path.clone();
                            move |this| this.disk_ui.menu.as_deref() == Some(path.as_str())
                        },
                        {
                            let path = path.clone();
                            move |this, _, cx| {
                                let shut = this.disk_ui.menu.as_deref() == Some(path.as_str());
                                this.disk_ui.menu = (!shut).then(|| path.clone());
                                cx.notify();
                            }
                        },
                    ),
            )
            .when(open, |anchor| {
                let item = |key: &'static str, label: String| {
                    menu_row(
                        SharedString::from(format!("resources-wt-menu-{key}")),
                        label.into(),
                        None,
                        false,
                        palette,
                    )
                    .debug_selector(move || format!("resources-wt-menu-{key}"))
                };
                let menu = menu_box("resources-wt-menu", 240., palette)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.disk_ui.menu = None;
                        cx.notify();
                    }))
                    .child(item("files", "Show in Files".into()).on_click(cx.listener({
                        let path = path.clone();
                        move |this, _, _, cx| {
                            this.disk_ui.menu = None;
                            this.host.show_in_files(&path, cx);
                            cx.notify();
                        }
                    })))
                    .when(output > 0 && !row.listed.live, |menu| {
                        menu.child(
                            item("clear", format!("Clear build output · {}", disk_size(output))).on_click(cx.listener(
                                {
                                    let path = path.clone();
                                    move |this, _, _, cx| {
                                        this.disk_ui.menu = None;
                                        this.clear_output(path.clone(), cx);
                                    }
                                },
                            )),
                        )
                    })
                    .when(removable, |menu| {
                        menu.child(
                            item("remove", "Remove…".into()).on_click(cx.listener(move |this, _, _, cx| {
                                this.ask_to_free(remove.clone(), cx);
                            })),
                        )
                    });
                anchor.child(drop_down(menu.into_any_element()))
            })
            .into_any_element()
    }
}
