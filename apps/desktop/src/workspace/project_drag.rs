//! Dragging a project or section in the sidebar, as the window wires it: the drag source on a project's head, the
//! drop target, and the drag's end. The drag's state, the raised copy and the drop line are the sidebar crate's
//! (`crates/nexus-desktop-sidebar/src/project_drag.rs`).

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::sidebar::{ROW, Sidebar, SidebarEvent};
use crate::palette::Palette;
pub(super) use nexus_desktop_sidebar::project_drag::ProjectSlot;
#[cfg(test)]
pub(super) use nexus_desktop_sidebar::project_drag::Spot;
use nexus_desktop_sidebar::project_drag::{LIFTED, ProjectDrag, drop_line};

impl Workspace {
    /// `head`, a project's head, made draggable: pressed and moved, it lifts the project named `name`.
    pub(super) fn project_drag_source(
        &self,
        head: AnyElement,
        slot: &ProjectSlot,
        name: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drag = ProjectDrag {
            key: slot.key.clone(),
            pinned: slot.pinned,
            name: SharedString::from(name.to_string()),
            palette,
        };
        let workspace = cx.entity().downgrade();
        let selector = format!("project-drag-{}", slot.key);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .child(head)
            .on_drag(drag, move |drag, _, _, cx| {
                let begun = workspace.update(cx, |this, cx| {
                    this.peek.dismiss();
                    // A session drag GPUI let go of outside every target left its state: end it.
                    this.sidebar.edit(cx, |sidebar, cx| {
                        sidebar.session_drag.stop_assists();
                        sidebar.drag_step(super::session_drag::Event::Cancel, cx);
                        sidebar.project_drag.lift(drag.key.clone(), drag.pinned);
                        cx.notify();
                    });
                });
                if let Err(error) = begun {
                    eprintln!("nexus-desktop-gpui: a project drag had no window: {error}");
                }
                cx.new(|_| drag.clone())
            })
            .into_any_element()
    }

    /// `block`, a project's head and its sessions, as a target for a dragged project: the line shows where it lands,
    /// and the dragged project's own block dims.
    pub(super) fn project_drop_target(
        &self,
        sb: &Sidebar,
        block: AnyElement,
        slot: ProjectSlot,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = slot.key.clone();
        let line = sb.project_drag.line(&key, cx);
        let dragged = sb.project_drag.dragging(cx) == Some(key.as_str());
        let dropped = slot.clone();
        let selector = format!("project-drop-{key}");
        let frame = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .child(block)
            .when_some(line, |frame, after| frame.child(drop_line(&key, after, palette)))
            .on_drag_move(sb.on(move |sb, event: &DragMoveEvent<ProjectDrag>, _, cx| {
                let position = event.event.position;
                // Above the project only from its head's upper half: below it anywhere else, as a session's family.
                let after = position.y > event.bounds.top() + px(ROW / 2.);
                if sb.project_drag.moved(&slot, event.bounds.contains(&position), after) {
                    cx.notify();
                }
            }))
            .on_drop(sb.on(move |sb, _: &ProjectDrag, _, cx| {
                if let Some(order) = sb.project_drag.dropped(&dropped) {
                    // Keeping the order is the window's (`on_sidebar_event`). Gateway projects keep an order of their
                    // own, so Local mode's stays as it was.
                    // The new design's one list keeps one order for its sections and projects together.
                    cx.emit(if dropped.mixed {
                        SidebarEvent::ReorderMixed(order)
                    } else if dropped.key.starts_with("section:") {
                        SidebarEvent::ReorderSections(
                            order
                                .into_iter()
                                .filter_map(|key| key.strip_prefix("section:").map(str::to_string))
                                .collect(),
                        )
                    } else if dropped.key.starts_with(super::gateway_groups::GATEWAY_KEY) {
                        SidebarEvent::ReorderGatewayProjects(order)
                    } else {
                        SidebarEvent::ReorderProjects(order)
                    });
                }
                cx.notify();
            }));
        if dragged {
            sb.project_drag
                .lift
                .draw(div().child(frame), format!("project-lifted-{key}"), |frame, value| {
                    frame.opacity(1. - (1. - LIFTED) * value)
                })
        } else {
            frame.into_any_element()
        }
    }

    /// Esc during a project drag: GPUI lets go of it, and nothing lands. False when no drag goes on.
    pub(super) fn cancel_project_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sidebar.state(cx).project_drag.dragging(cx).is_none() {
            return false;
        }
        cx.stop_active_drag(window);
        self.end_project_drag(cx);
        true
    }

    /// A session row was lifted: a project drag GPUI let go of outside every project ends.
    pub(super) fn end_project_drag(&mut self, cx: &mut Context<Self>) {
        self.sidebar.edit(cx, |sidebar, cx| {
            sidebar.project_drag.cancel();
            cx.notify();
        });
    }
}

#[cfg(test)]
#[path = "project_drag_tests.rs"]
mod tests;
