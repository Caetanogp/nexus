//! The window's ask to bring a section or project just made into the sidebar list's view. The ask and the marker
//! that scrolls to the head live in the sidebar crate (`crates/nexus-desktop-sidebar/src/reveal.rs`).

use gpui_kit::*;

use super::sidebar::Sidebar;
pub(super) use nexus_desktop_sidebar::reveal::Reveal;

impl Sidebar {
    /// Bring the head `key` names into the list's view when it next draws: a project's id, or a section's
    /// `project_groups::section_key`. The window asks through `sidebar.edit`.
    pub(super) fn reveal(&mut self, key: &str, cx: &mut Context<Sidebar>) {
        self.reveal.ask(key);
        cx.notify();
    }
}
