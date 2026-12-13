//! What the sidebar needs from its window, as a trait, so the sidebar's view holds no `Workspace` and can move into the
//! sidebar crate (`crates/nexus-desktop-sidebar`), as the side chat's `SideHost` did. The Workspace is the one host.

use std::rc::Rc;

use gpui_kit::*;

use super::Workspace;
use super::sidebar::Sidebar;
use crate::palette::Palette;

pub(super) trait SidebarHost {
    /// Draw the sidebar again whenever the window's data changes, as its rows read it.
    fn observe(&self, cx: &mut Context<Sidebar>) -> Option<Subscription>;
    /// The sidebar's panel, its rows drawn from the window's data and `sidebar`'s own state. `None` once the window
    /// is gone.
    fn render_panel(&self, sidebar: &Sidebar, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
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
}

/// The Workspace `workspace` as the sidebar's host.
pub(super) fn host(workspace: &Entity<Workspace>) -> Rc<dyn SidebarHost> {
    Rc::new(workspace.downgrade())
}
