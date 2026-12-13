//! What the sidebar needs from its window, as a trait, so the sidebar's view holds no window of the app's. The app's
//! Workspace is the one host (`apps/desktop/src/workspace/sidebar_host.rs`), as for the side chat's `SideHost`.

use gpui_kit::*;
use nexus_desktop_ui::palette::ThemeChoice;

use crate::edge_cue::{Cue, Snapshot, Target};
use crate::session_drop::Place;
use crate::view::Sidebar;

pub trait SidebarHost {
    /// Draw the sidebar again whenever the window's data changes, as its rows read it.
    fn observe(&self, cx: &mut Context<Sidebar>) -> Option<Subscription>;
    /// The sidebar's panel, its rows drawn from the window's data and `sidebar`'s own state. `None` once the window
    /// is gone.
    fn render_panel(&self, sidebar: &Sidebar, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
    /// The window's theme; `None` once the window is gone.
    fn theme(&self, cx: &App) -> Option<ThemeChoice>;
    /// Whether a search narrows the sidebar's list.
    fn filtering(&self, cx: &App) -> bool;
    /// The edge cue for where the list last put its waiting marks (`edge_cue.rs`).
    fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue>;
    /// Bring the waiting session `target` into the list's view, `list`, and open it.
    fn go_to_waiting(&self, target: &Target, list: &ScrollHandle, window: &mut Window, cx: &mut App);
    /// Unfold the project or section `place`, so a waiting session's row in it shows.
    fn unfold(&self, place: &Place, cx: &mut App);
}
