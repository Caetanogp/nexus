//! Bulk selection on the Sessions tab (board S3): the boxes, Shift-click, and the docked bar that stops or archives
//! the picked sessions. The rules are in [`crate::selection`].

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt as _, AnyElement, Context, FontWeight, Hsla, SharedString, div, px};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens::radius;

use crate::page::{GUTTER, ResourcesPage};
use crate::selection::{HeaderBox, bar_words};
use crate::session_list::Line;

/// The box column's width.
pub const CHECK_W: f32 = 28.;

impl ResourcesPage {
    /// A click on a row's box, or on a row while rows are picked. Shift ranges from the last click.
    pub(crate) fn pick(&mut self, id: &str, shift: bool, cx: &mut Context<Self>) {
        let ui = &mut self.sessions_ui;
        if shift {
            let shown: Vec<&str> = ui.shown.iter().map(String::as_str).collect();
            ui.selection.range(id, &shown);
        } else {
            ui.selection.toggle(id);
        }
        cx.notify();
    }

    /// ✕, Esc, or a bulk action done: the selection clears and the bar fades out over `UI_EXIT` (board X1). Less
    /// motion takes it away at once.
    pub(crate) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.sessions_ui.selection.is_empty() {
            return;
        }
        if !cx.reduce_motion() {
            self.bar_leaving = Some(self.sessions_ui.selection.clone());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(motion::UI_EXIT).await;
                this.update(cx, |this, cx| {
                    this.bar_leaving = None;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        self.sessions_ui.selection.clear();
        cx.notify();
    }

    pub(crate) fn render_header_box(
        &self,
        shown: &[String],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ids: Vec<&str> = shown.iter().map(String::as_str).collect();
        let state = self.sessions_ui.selection.header(&ids);
        div().w(px(CHECK_W)).flex_none().child(
            check_box("resources-check-all", state, palette)
                // Unpicked, the header box shows only while the header is hovered, as the rows' boxes.
                .when(state == HeaderBox::None, |check| {
                    check.opacity(0.).hover(|style| style.opacity(1.))
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let ui = &mut this.sessions_ui;
                    let shown: Vec<&str> = ui.shown.iter().map(String::as_str).collect();
                    ui.selection.header_click(&shown);
                    cx.notify();
                })),
        )
    }

    pub(crate) fn render_row_box(
        &self,
        id: &str,
        picked: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = if picked { HeaderBox::All } else { HeaderBox::None };
        let group = SharedString::from(format!("resources-row-{id}"));
        let id = id.to_string();
        div().w(px(CHECK_W)).flex_none().child(
            check_box(SharedString::from(format!("resources-check-{id}")), state, palette)
                // The box shows on hover, as in the sidebar's select mode, and stays while picked.
                .when(!picked, |check| {
                    check.opacity(0.).group_hover(group, |style| style.opacity(1.))
                })
                .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.pick(&id, event.modifiers().shift, cx);
                })),
        )
    }

    /// The docked bar while rows are picked (board S3): what they hold, Stop, Archive and ✕.
    pub(crate) fn render_bulk_bar(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.sessions_ui.selection.is_empty() {
            let leaving = self.bar_leaving.as_ref()?;
            let bar = self.render_bar_for(leaving, "resources-bulk-leaving", palette, cx)?;
            return Some(
                bar_dock(
                    bar.with_animation(
                        "resources-bulk-out",
                        Animation::new(motion::UI_EXIT).with_easing(motion::ease_out),
                        |bar, t| bar.opacity(1. - t),
                    ),
                    palette,
                )
                .into_any_element(),
            );
        }
        let bar = self.render_bar_for(&self.sessions_ui.selection, "resources-bulk", palette, cx)?;
        // The bar rises 8 px and fades in over `UI`, ease out. Less motion shows it in place.
        let bar = bar.with_animation(
            "resources-bulk-in",
            Animation::new(motion::UI).with_easing(motion::ease_out),
            |bar, t| bar.opacity(t).relative().top(px(8. * (1. - t))),
        );
        Some(bar_dock(bar, palette).into_any_element())
    }

    fn render_bar_for(
        &self,
        selection: &crate::selection::Selection,
        selector: &'static str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Div> {
        let derived = &self.sessions_ui.derived;
        let picked: Vec<&Line> = derived
            .lines
            .iter()
            .filter(|line| selection.has(&line.row.id))
            .map(|line| &**line)
            .collect();
        if picked.is_empty() {
            return None;
        }
        let (count, note) = bar_words(&picked);
        let live: Vec<String> = picked
            .iter()
            .filter(|line| line.state.live())
            .map(|line| line.row.id.clone())
            .collect();
        let open: Vec<String> = picked
            .iter()
            .filter(|line| !line.row.archived)
            .map(|line| line.row.id.clone())
            .collect();
        // "Stop and free disk…": stop the live ones, then remove each worktree that can go (board S3). The plan is
        // built on click; drawing only asks whether any picked worktree can go.
        let ids: Vec<String> = picked.iter().map(|line| line.row.id.clone()).collect();
        let can_free = ids.iter().any(|id| derived.freeable.contains(id));
        let stop_first = live.clone();
        let free_label = if live.is_empty() {
            "Free disk…"
        } else {
            "Stop and free disk…"
        };
        let bar = h_flex()
            .debug_selector(move || selector.into())
            .h(px(52.))
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(6.))
            .bg(palette.raised)
            .border_1()
            .border_color(palette.border)
            .rounded(px(radius::CONTROL))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(count))
                    .when(!note.is_empty(), |text| {
                        text.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(palette.muted)
                                .child(note),
                        )
                    }),
            )
            .when(!live.is_empty(), |bar| {
                bar.child(
                    bulk_button("resources-bulk-stop", Lucide::Square, "Stop", palette).on_click(cx.listener(
                        move |this, _, _, cx| {
                            for id in &live {
                                this.host.stop(id, cx);
                            }
                            this.clear_selection(cx);
                        },
                    )),
                )
            })
            .when(can_free, |bar| {
                let live = stop_first;
                bar.child(
                    bulk_button("resources-bulk-free", Lucide::BrushCleaning, free_label, palette).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                            let free = this.free_plan_for(&ids, &live, cx);
                            this.ask_to_free(free, cx);
                            this.clear_selection(cx);
                        }),
                    ),
                )
            })
            .when(!open.is_empty(), |bar| {
                bar.child(
                    bulk_button("resources-bulk-archive", Lucide::Archive, "Archive", palette).on_click(cx.listener(
                        move |this, _, window, cx| {
                            for id in &open {
                                this.host.archive(id, window, cx);
                            }
                            this.clear_selection(cx);
                        },
                    )),
                )
            })
            .child(
                div()
                    .id("resources-bulk-clear")
                    .debug_selector(|| "resources-bulk-clear".into())
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(glyph(Lucide::X, palette.icon))
                    .on_click(cx.listener(|this, _, _, cx| this.clear_selection(cx))),
            );
        Some(bar)
    }
}

/// Where the bar docks: under a hairline, below the scroll area.
fn bar_dock(bar: impl IntoElement, palette: Palette) -> gpui_kit::Div {
    div()
        .flex_none()
        .px(px(GUTTER))
        .pt(px(12.))
        .pb(px(16.))
        .border_t_1()
        .border_color(palette.border)
        .child(bar)
}

/// The check's and the dash's color on the strong fill. `palette.background` is see-through at Frost and Glass, so a mark
/// in it fades into the fill.
pub(crate) fn mark_ink(palette: Palette) -> Hsla {
    palette.primary_foreground
}

/// A 16 px box: empty, a dash for some, a check for all.
pub(crate) fn check_box(
    id: impl Into<gpui_kit::ElementId>,
    state: HeaderBox,
    palette: Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let id = id.into();
    let selector = id.to_string();
    let filled = state != HeaderBox::None;
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .border_1()
        .border_color(if filled { palette.strong } else { palette.icon })
        .when(filled, |check| check.bg(palette.strong))
        .when(state == HeaderBox::All, |check| {
            check.child(glyph(Lucide::Check, mark_ink(palette)).size(px(11.)))
        })
        .when(state == HeaderBox::Mixed, |check| {
            check.child(div().w(px(8.)).h(px(2.)).rounded(px(1.)).bg(mark_ink(palette)))
        })
}

/// A bar's small pill with its icon before the label (`.pill.sm`).
fn bulk_button(
    id: &'static str,
    icon: Lucide,
    label: &'static str,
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
        .bg(palette.selected)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .cursor_pointer()
        .hover(|style| style.bg(palette.thumb))
        .child(glyph(icon, palette.foreground))
        .child(label)
}
