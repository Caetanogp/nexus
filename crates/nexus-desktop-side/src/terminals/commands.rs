//! A session's shells before it starts, drawn as the Commands tab it has once it starts (`shared_terminals/view.rs`):
//! the same toolbar, empty state and rows. A draft has no stored session, so its shells cannot be shared commands
//! yet. Each terminal is one row; open, it shows its shells side by side or stacked in the row's output well.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{MAX_SPLIT, SplitAxis, TerminalSet};
use crate::INSET;
use crate::pages::ui;
use crate::palette::Palette;
use crate::shared_terminals::{ROW, ROW_RADIUS, folder_slot, pane_frame, pane_item, row_button};
use crate::ui::buttons::glyph;
use crate::well;

/// What New shell does, from the toolbar or the empty state.
pub type NewShell = Rc<dyn Fn(&mut Window, &mut App)>;

/// The detail under "No commands running": the agent's commands come once the session starts.
pub const EMPTY_DETAIL: &str =
    "Commands the agent runs show here once the session starts. Open a shell of your own with New shell.";

/// The pane with no shell: the toolbar and the empty state, as the Commands tab with no command.
pub fn render_empty(new_shell: NewShell, palette: Palette) -> AnyElement {
    let again = new_shell.clone();
    let body = div()
        .id("commands-pane-empty")
        .size_full()
        .overflow_y_scroll()
        .child(
            ui::empty_state(Lucide::SquareTerminal, "No commands running", EMPTY_DETAIL, palette).child(
                ui::button("commands-empty-shell", "New shell", palette)
                    .on_click(move |_, window, cx| again(window, cx)),
            ),
        )
        .into_any_element();
    inset(pane_frame(vec![toolbar(0, Some(new_shell), palette)], body))
}

/// The Active tab, alone as the Commands tab's while History is off, and New shell: dimmed, saying why, with no
/// `new_shell` at the terminal limit.
fn toolbar(active: usize, new_shell: Option<NewShell>, palette: Palette) -> AnyElement {
    let button = ui::ghost_button("commands-native-shell", "New shell", palette);
    let button = match new_shell {
        Some(new_shell) => button.on_click(move |_, window, cx| new_shell(window, cx)),
        None => button
            .opacity(0.55)
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(super::FULL).build(window, cx)),
    };
    h_flex()
        .gap(px(8.))
        .child(ui::tabs(palette).child(
            ui::tab("commands-active", format!("Active {active}"), true, palette).tooltip(|window, cx| {
                let tip = crate::shared_terminals::Tab::Active.tip();
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            }),
        ))
        .child(div().flex_1())
        .child(button)
        .into_any_element()
}

/// The pane's inset from the Workbench's edges, as `render_commands_body` gives the Commands tab.
fn inset(pane: AnyElement) -> AnyElement {
    div()
        .id("native-commands-pane")
        .size_full()
        .min_h(px(0.))
        .overflow_hidden()
        .px(px(INSET))
        .pt(px(INSET))
        .child(pane)
        .into_any_element()
}

/// The well key of terminal `id`'s row (`side::well`).
pub(super) fn well_key(id: usize) -> SharedString {
    SharedString::from(format!("draft-{id}"))
}

fn wells(set: &mut TerminalSet) -> &mut well::Wells {
    &mut set.wells
}

/// What drags a divider between two shells of a split: the terminal's id and the shell before the divider.
#[derive(Clone)]
struct DividerDrag {
    group: usize,
    divider: usize,
}

impl Render for DividerDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl TerminalSet {
    pub(super) fn render_commands(&mut self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let set = cx.entity().downgrade();
        let new_shell: NewShell = Rc::new(move |window, cx| {
            if let Some(set) = set.upgrade() {
                set.update(cx, |set, cx| {
                    set.wells.restore();
                    if set.add(cx) {
                        set.focus(window, cx);
                    }
                });
            }
        });
        if self.groups.is_empty() {
            return render_empty(new_shell, palette);
        }
        let motion = !cx.reduce_motion();
        let maximized = self
            .wells
            .maximized()
            .and_then(|key| self.groups.iter().position(|group| &well_key(group.id) == key));
        // Newest first, as the Commands tab lists; a maximized well's row alone.
        let rows: Vec<AnyElement> = match maximized {
            Some(ix) => vec![pane_item(self.render_command_row(ix, motion, palette, window, cx))],
            None => (0..self.groups.len())
                .rev()
                .map(|ix| pane_item(self.render_command_row(ix, motion, palette, window, cx)))
                .collect(),
        };
        let list = v_flex().w_full().children(rows);
        // The other rows fade back in once after a maximized well gives the pane back.
        let list = match (maximized, self.wells.restores()) {
            (None, Some(restore)) if motion => {
                crate::motion::fade_in(list, SharedString::from(format!("draft-restore-{restore}"))).into_any_element()
            }
            _ => list.into_any_element(),
        };
        // The probe stays outside the scroll, so it notes the pane's visible foot.
        let body = div()
            .relative()
            .size_full()
            .child(self.wells.pane_probe())
            .child(
                div()
                    .id("commands-pane-rows")
                    .size_full()
                    .when(maximized.is_none(), |body| body.overflow_y_scroll())
                    .child(list),
            )
            .into_any_element();
        let new_shell = self.can_add().then_some(new_shell);
        let mut header = vec![toolbar(self.groups.len(), new_shell.clone(), palette)];
        if new_shell.is_none() {
            header.push(self.render_full_line(palette, cx));
        }
        inset(pane_frame(header, body))
    }

    /// At the limit, under the toolbar, as the terminal strip says it: why New shell is off, and the offer to close the
    /// oldest idle terminal, or that every one runs something.
    fn render_full_line(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let offer = self.idle_offer(cx).map(|(id, name)| {
            ui::ghost_button("commands-close-idle", super::close_offer(&name), palette)
                .debug_selector(|| "commands-close-idle".into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_idle(id, window, cx);
                }))
        });
        let none_idle = offer.is_none();
        h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .text_size(px(12.))
            .text_color(palette.faint)
            .child(super::FULL)
            .when(none_idle, |line| line.child(super::NONE_IDLE))
            .children(offer)
            .into_any_element()
    }

    /// A terminal as a command's row: chevron, running mark, name, folder, Split, Maximize and Stop;
    /// open, its shells in their well.
    fn render_command_row(
        &self,
        ix: usize,
        motion: bool,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.groups[ix];
        let id = group.id;
        let key = well_key(id);
        let open = !self.collapsed.contains(&id);
        let split = group.shells.len();
        let maximized = self.wells.is_maximized(&key);
        let row = h_flex()
            .id(("draft-command-row", id))
            .debug_selector(move || format!("draft-command-row-{id}"))
            .group("command-row")
            .w_full()
            .h(px(ROW))
            .flex_none()
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .active(|style| style.opacity(0.8))
            .child(
                glyph(
                    if open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    },
                    palette.faint,
                )
                .size(px(12.))
                .flex_none(),
            )
            .child(running_mark(id, motion, palette))
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.45))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(palette.foreground)
                    .child(group.name.clone()),
            )
            .child(folder_slot(&self.dir.to_string_lossy(), &[], palette))
            .when(split > 1, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(format!("{split} shells")),
                )
            })
            .when(open && split < MAX_SPLIT, |row| {
                row.children([SplitAxis::Side, SplitAxis::Stacked].map(|axis| {
                    let (slug, icon) = match axis {
                        SplitAxis::Side => ("split", Lucide::Columns2),
                        SplitAxis::Stacked => ("split-down", Lucide::Rows2),
                    };
                    well::icon_button(
                        SharedString::from(format!("draft-{slug}-{id}")),
                        icon,
                        axis.label(),
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.split_group(ix, None, axis, window, cx);
                    }))
                }))
            })
            .when(open, |row| {
                let key = key.clone();
                row.child(
                    well::maximize_button(&key.clone(), maximized, palette).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.wells.toggle_maximized(&key);
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                row_button(&format!("draft-{id}"), "stop", "Stop", false, true, palette).on_click(cx.listener(
                    move |this, _, window, cx| {
                        // The row under it opens and closes on a click; this one only acts.
                        cx.stop_propagation();
                        this.close_group(ix, window, cx);
                    },
                )),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.collapsed.remove(&id) {
                    this.choose(ix, window, cx);
                } else {
                    this.collapsed.insert(id);
                    if this.wells.is_maximized(&well_key(id)) {
                        this.wells.restore();
                    }
                    cx.notify();
                }
            }));
        if !open {
            return row.into_any_element();
        }
        let hidden = if maximized { self.groups.len() - 1 } else { 0 };
        let details = v_flex()
            .w_full()
            .min_w(px(0.))
            .gap(px(8.))
            .pl(px(well::INDENT))
            .pr(px(8.))
            .pt(px(2.))
            .pb(px(well::FOOT))
            // The row shows the folder; a maximized well notes the rows it hides.
            .children(well::hidden_note(hidden, palette))
            .child(self.render_well(ix, palette, window, cx));
        v_flex()
            .w_full()
            .min_w(px(0.))
            .child(row)
            .child(details)
            .into_any_element()
    }

    /// Terminal `ix`'s shells in their well, side by side or stacked on hairlines that drag.
    fn render_well(&self, ix: usize, palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let group = &self.groups[ix];
        let id = group.id;
        let stacked = group.axis == SplitAxis::Stacked;
        let shares = self.shares_of(group);
        let focused = group
            .shells
            .iter()
            .position(|shell| shell.read(cx).focus_handle().contains_focused(window, cx));
        let size = group
            .shells
            .get(focused.unwrap_or(group.focused))
            .map(|shell| shell.read(cx).size());
        // A cell's size along the split, for the dividers' whole-cell steps: the shells share one font.
        let cell = if stacked {
            Some(crate::terminal::LINE_HEIGHT)
        } else {
            group.shells.first().and_then(|shell| shell.read(cx).cell_width())
        };
        let mut shells: Vec<AnyElement> = Vec::new();
        for (at, shell) in group.shells.iter().enumerate() {
            if at > 0 {
                shells.push(divider(id, at - 1, stacked, palette));
            }
            let cell = div().min_w(px(0.)).min_h(px(0.));
            let cell = if stacked {
                cell.w_full().h(relative(shares[at]))
            } else {
                cell.h_full().w(relative(shares[at]))
            };
            let cell = cell.child(shell.clone());
            shells.push(if self.arrived == Some(shell.entity_id()) {
                let arrive = SharedString::from(format!("split-arrive-{}", shell.entity_id()));
                crate::motion::slide_in(cell, arrive).into_any_element()
            } else {
                cell.into_any_element()
            });
        }
        let body = if stacked { v_flex() } else { h_flex() };
        let body = body
            .id(SharedString::from(format!("draft-shells-{id}")))
            .size_full()
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DividerDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                if drag.group != id {
                    return;
                }
                let (Some(cell), bounds) = (cell, event.bounds) else {
                    return;
                };
                let (at, length) = if stacked {
                    (event.event.position.y - bounds.top(), bounds.size.height)
                } else {
                    (event.event.position.x - bounds.left(), bounds.size.width)
                };
                this.drag_divider(id, drag.divider, f32::from(at), f32::from(length), cell, cx);
            }))
            .children(shells)
            .into_any_element();
        let look = well::Look {
            focused: focused.is_some(),
            size,
        };
        well::render(well_key(id), &self.wells, wells, body, look, palette, cx)
    }
}

/// The hairline between two shells of a split, with a 9px strip over it that drags it: upright side by side, flat
/// stacked.
fn divider(group: usize, divider: usize, stacked: bool, palette: Palette) -> AnyElement {
    let grip = div()
        .id(SharedString::from(format!("draft-divider-{group}-{divider}")))
        .absolute()
        .occlude()
        .on_drag(DividerDrag { group, divider }, |drag, _, _, cx| {
            cx.new(|_| drag.clone())
        });
    let grip = if stacked {
        grip.left_0().right_0().top(px(-4.)).h(px(9.)).cursor_row_resize()
    } else {
        grip.top_0().bottom_0().left(px(-4.)).w(px(9.)).cursor_col_resize()
    };
    let line = div().relative().flex_none().bg(palette.border);
    let line = if stacked {
        line.h(px(1.)).w_full()
    } else {
        line.w(px(1.)).h_full()
    };
    line.child(grip).into_any_element()
}

/// A running shell's mark: the Commands tab's dot, breathing at 30 frames a second unless motion is reduced.
fn running_mark(id: usize, motion: bool, palette: Palette) -> AnyElement {
    let dot = div().size(px(7.)).rounded_full().bg(palette.foreground);
    let dot = if motion {
        dot.with_animation(
            SharedString::from(format!("draft-command-breathe-{id}")),
            Animation::new(crate::motion::PULSE)
                .repeat()
                .with_max_fps(crate::motion::LOOP_FPS)
                .with_easing(pulsating_between(0.35, 1.0)),
            |dot, delta| dot.opacity(delta),
        )
        .into_any_element()
    } else {
        dot.into_any_element()
    };
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(dot)
        .into_any_element()
}
