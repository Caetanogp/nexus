//! What the sidebar needs from its window, as a trait, so the sidebar's view holds no `Workspace` and can move into the
//! sidebar crate (`crates/nexus-desktop-sidebar`), as the side chat's `SideHost` did. The Workspace is the one host.

use std::rc::Rc;

use gpui_kit::*;

use super::Workspace;
use super::session_drop::Place;
use super::sidebar::Sidebar;
use super::sidebar_edge_cue::{Cue, Snapshot, Target};
use crate::palette::{Palette, ThemeChoice};

pub(super) trait SidebarHost {
    /// Draw the sidebar again whenever the window's data changes, as its rows read it.
    fn observe(&self, cx: &mut Context<Sidebar>) -> Option<Subscription>;
    /// The sidebar's panel, its rows drawn from the window's data and `sidebar`'s own state. `None` once the window
    /// is gone.
    fn render_panel(&self, sidebar: &Sidebar, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
    /// The window's theme; `None` once the window is gone.
    fn theme(&self, cx: &App) -> Option<ThemeChoice>;
    /// Whether a search narrows the sidebar's list.
    fn filtering(&self, cx: &App) -> bool;
    /// The edge cue for where the list last put its waiting marks (`sidebar_edge_cue.rs`).
    fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue>;
    /// Bring the waiting session `target` into the list's view, `list`, and open it.
    fn go_to_waiting(&self, target: &Target, list: &ScrollHandle, window: &mut Window, cx: &mut App);
    /// Unfold the project or section `place`, so a waiting session's row in it shows.
    fn unfold(&self, place: &Place, cx: &mut App);
}

impl SidebarHost for WeakEntity<Workspace> {
    fn observe(&self, cx: &mut Context<Sidebar>) -> Option<Subscription> {
        let workspace = self.upgrade()?;
        Some(cx.observe(&workspace, |_, _, cx| cx.notify()))
    }

    fn render_panel(&self, sidebar: &Sidebar, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let workspace = self.upgrade()?;
        Some(workspace.update(cx, |workspace, cx| {
            let palette = Palette::for_choice(workspace.theme, window.appearance());
            workspace
                .render_sidebar_panel(sidebar, palette, window, cx)
                .into_any_element()
        }))
    }

    fn theme(&self, cx: &App) -> Option<ThemeChoice> {
        Some(self.upgrade()?.read(cx).theme)
    }

    fn filtering(&self, cx: &App) -> bool {
        self.upgrade().is_some_and(|workspace| {
            let workspace = workspace.read(cx);
            workspace.filtering(workspace.sidebar.state(cx))
        })
    }

    fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue> {
        self.upgrade()?.read(cx).edge_cue(snapshot, cx)
    }

    fn go_to_waiting(&self, target: &Target, list: &ScrollHandle, window: &mut Window, cx: &mut App) {
        if let Some(workspace) = self.upgrade() {
            workspace.update(cx, |workspace, cx| workspace.go_to_waiting(target, list, window, cx));
        }
    }

    fn unfold(&self, place: &Place, cx: &mut App) {
        let Some(workspace) = self.upgrade() else {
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
    Rc::new(workspace.downgrade())
}
