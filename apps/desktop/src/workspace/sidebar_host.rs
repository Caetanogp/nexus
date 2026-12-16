//! The Workspace as the sidebar's host: what the sidebar crate's view (`crates/nexus-desktop-sidebar`, `host.rs`)
//! needs from its window, as the side chat's `SideHost` does.

use std::rc::Rc;

use gpui_kit::*;

use super::Workspace;
use super::session_drop::Place;
use super::sidebar::Sidebar;
use super::sidebar_edge_cue::{Cue, Snapshot, Target};
use crate::palette::{Palette, ThemeChoice};
pub(super) use nexus_desktop_sidebar::host::SidebarHost;

/// The Workspace as the sidebar's host. A wrapper, as the trait is the sidebar crate's.
pub(super) struct WindowHost(pub(super) WeakEntity<Workspace>);

impl SidebarHost for WindowHost {
    fn observe(&self, cx: &mut Context<Sidebar>) -> Option<Subscription> {
        let workspace = self.0.upgrade()?;
        Some(cx.observe(&workspace, |_, _, cx| cx.notify()))
    }

    fn render_panel(&self, sidebar: &Sidebar, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        #[cfg(test)]
        super::pane::drawn::record(super::pane::Region::Sidebar);
        let workspace = self.0.upgrade()?;
        Some(workspace.update(cx, |workspace, cx| {
            let palette = Palette::for_choice(workspace.theme, window.appearance());
            workspace
                .render_sidebar_panel(sidebar, palette, window, cx)
                .into_any_element()
        }))
    }

    fn theme(&self, cx: &App) -> Option<ThemeChoice> {
        Some(self.0.upgrade()?.read(cx).theme)
    }

    fn filtering(&self, cx: &App) -> bool {
        self.0.upgrade().is_some_and(|workspace| {
            let workspace = workspace.read(cx);
            workspace.filtering(workspace.sidebar.state(cx))
        })
    }

    fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue> {
        self.0.upgrade()?.read(cx).edge_cue(snapshot, cx)
    }

    fn go_to_waiting(&self, target: &Target, list: &ScrollHandle, window: &mut Window, cx: &mut App) {
        if let Some(workspace) = self.0.upgrade() {
            workspace.update(cx, |workspace, cx| workspace.go_to_waiting(target, list, window, cx));
        }
    }

    fn unfold(&self, place: &Place, cx: &mut App) {
        let Some(workspace) = self.0.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.sidebar.edit(cx, |sidebar, cx| match place {
                Place::Section(id) => sidebar.fold_section(id, false, cx),
                Place::Project(id) => sidebar.fold_project(id, false, cx),
                Place::Aside(_) | Place::Archived => {}
            })
        });
    }
}

/// The Workspace `workspace` as the sidebar's host.
pub(super) fn host(workspace: &Entity<Workspace>) -> Rc<dyn SidebarHost> {
    Rc::new(WindowHost(workspace.downgrade()))
}
