//! The sidebar's hold as the window decides it: whether it holds (the pointer on the card, a sidebar menu, a drag)
//! and a project's sessions in held order. The hold's rule, its glides and the pointer watch are the sidebar crate's
//! (`crates/nexus-desktop-sidebar/src/hold.rs`).

use std::collections::HashMap;

use gpui_kit::*;

use super::Workspace;
use super::overlay::Overlay;
use super::sidebar::Sidebar;
use crate::code::CodeSession;

impl Workspace {
    /// Whether the sidebar holds its rows: the pointer is on its card, one of its menus is open, or a drag goes on.
    pub(super) fn sidebar_held(&self, sb: &Sidebar, cx: &App) -> bool {
        sb.hold.inside()
            || cx.has_active_drag()
            || match &self.overlay {
                Some(
                    Overlay::ProjectMenu(_)
                    | Overlay::SectionMenu(_)
                    | Overlay::RowMenu(_)
                    | Overlay::AddGroupMenu
                    | Overlay::LocalHeadMenu,
                ) => true,
                Some(Overlay::SessionMenu(menu)) => !menu.in_title,
                _ => false,
            }
    }

    /// `sessions`, a project's in their order now, as the sidebar shows them: in tree order (`session_tree.rs`),
    /// held while the sidebar holds.
    pub(super) fn hold_sessions<'a>(
        &self,
        sb: &Sidebar,
        project: &str,
        sessions: Vec<&'a CodeSession>,
        cx: &App,
    ) -> Vec<&'a CodeSession> {
        let tree = super::session_tree::tree(&sessions);
        let current: Vec<&str> = tree.iter().map(|(session, _)| session.id.as_str()).collect();
        // A cloud session read from its machine takes its id there: it is the row that was here, not a new one.
        for session in sessions.iter().filter(|session| session.machine.is_some()) {
            for id in self.other_ids(session) {
                sb.hold.renamed(project, &id, &session.id);
            }
        }
        let now = cx.background_executor().now();
        let dragged = self.groups.groups.session_order(project);
        let held = self.sidebar_held(sb, cx);
        let shown = sb.hold.order(project, &current, dragged, held, now, cx.reduce_motion());
        let by_id: HashMap<&str, &'a CodeSession> = tree
            .iter()
            .map(|(session, _)| (session.id.as_str(), *session))
            .collect();
        shown.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect()
    }
}

#[cfg(test)]
#[path = "sidebar_hold_tests.rs"]
mod tests;
