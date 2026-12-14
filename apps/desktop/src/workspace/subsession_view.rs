//! A subsession beside its parent. "Open in Workbench" opens the parent and shows the child in the parent's Workbench,
//! in the Overview tab's detail for the child's node (`agents_tool/detail.rs`), so the parent's conversation stays in
//! the main area. The detail's head then offers Stop (this subsession and the ones it started, as the crew line's Stop
//! does for a whole tree: `linked/halts.rs` through `wb_stop`) and ↗ (the child full size, as its own session).
//!
//! `Workspace::open_subsession_beside` (`agents_tool.rs`, beside the Overview it opens) is the one action: the child
//! row's menu, the "Received results" rows and the subsession card call it. `Workspace::stop_subsession` is the head's
//! Stop. The rules are plain functions here: [`beside`] and [`header_actions`].

use nexus_workbench::crew_fold::AgentKind;

use crate::code::CodeSession;

/// The menu item's and the results row's words.
pub(super) const OPEN_BESIDE: &str = "Open in Workbench";
/// The ↗ in the child's head in the Workbench.
pub(super) const OPEN_FULL: &str = "Open full size";
/// The Stop in the child's head in the Workbench.
pub(super) const STOP_TIP: &str = "Stop this subsession, and the ones it started. Only you can start them again.";

/// Where "Open in Workbench" goes: the parent to open, and the child's node in the parent's Overview tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Beside {
    pub parent: String,
    /// The child's node in its parent's crew (`crew_fold/linked.rs` names it `session:<id>`).
    pub node: String,
}

/// The crew node of subsession `id`, as its parent's Agents tab names it.
pub(super) fn node_of(id: &str) -> String {
    format!("session:{id}")
}

/// The subsession a crew node stands for: None for a sub-agent, a command or the lead.
pub(super) fn session_of(node: &str) -> Option<&str> {
    node.strip_prefix("session:").filter(|id| !id.is_empty())
}

/// Where `session` opens beside its parent. None for a session no other one started, a side chat (it already sits
/// beside its parent, in its own tab) and an archived one (its parent's Overview no longer lists it).
pub(super) fn beside(session: &CodeSession) -> Option<Beside> {
    let parent = session.parent.as_deref().filter(|parent| *parent != session.id)?;
    if session.side_chat || session.archived {
        return None;
    }
    Some(Beside {
        parent: parent.to_string(),
        node: node_of(&session.id),
    })
}

/// What a node's head in the Overview tab offers on top of the tab's own controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HeaderActions {
    /// Stop this subsession and its own subsessions.
    pub stop: bool,
    /// Open it full size, as its own session.
    pub full_size: bool,
}

/// Only a subsession gets them: Stop while it works and this computer can reach it, ↗ always. A sub-agent or a command
/// keeps the tab's own controls, and the lead is the conversation beside it.
pub(super) fn header_actions(kind: AgentKind, live: bool, controllable: bool) -> HeaderActions {
    if kind != AgentKind::Linked {
        return HeaderActions::default();
    }
    HeaderActions {
        stop: live && controllable,
        full_size: true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{View, Workspace};
    use super::*;
    use gpui_kit::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute: the standard one is meant here.
    use core::prelude::v1::test;

    fn session(id: &str, parent: Option<&str>) -> CodeSession {
        let mut thread: nexus_workbench::event::ThreadSummary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "title": id, "agent": "codex", "model": null, "permissionMode": "default",
            "via": "nexus", "status": "running", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
            "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false,
        }))
        .expect("thread");
        thread.parent_thread_id = parent.map(str::to_string);
        CodeSession::of(thread)
    }

    /// The parent open, its Overview resting (no read), and its child listed in the same project.
    fn parent_open(cx: &mut gpui_kit::TestAppContext) -> (Entity<Workspace>, &mut gpui_kit::VisualTestContext) {
        let (workspace, cx) = crate::workspace::code_nav::tests::fixture(cx);
        workspace.update(cx, |workspace, cx| {
            let mut child = crate::workspace::session_keys::tests::session("child");
            child.project_id = "proj".into();
            child.parent = Some("nav-test".into());
            workspace.projects[0].sessions.push(child);
            workspace.side.agents = Some(super::super::agents_tool::AgentsTool::resting("nav-test".into(), cx));
        });
        (workspace, cx)
    }

    #[gpui_kit::test]
    fn open_beside_shows_the_child_in_the_parents_overview(cx: &mut gpui_kit::TestAppContext) {
        let (workspace, cx) = parent_open(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_subsession_beside("child", window, cx);
            assert!(
                matches!(&workspace.view, View::Code(view) if view.id == "nav-test"),
                "the parent's conversation stays in the main area"
            );
            assert!(workspace.side.showing(super::super::side_pane::Tool::Agents));
            assert!(workspace.agent_panel_shows("session:child"));
        });
    }

    #[gpui_kit::test]
    fn a_session_with_no_parent_opens_full_size(cx: &mut gpui_kit::TestAppContext) {
        let (workspace, cx) = parent_open(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_subsession_beside("nav-test", window, cx);
            assert!(!workspace.agent_panel_shows("session:nav-test"));
            assert!(matches!(&workspace.view, View::Code(view) if view.id == "nav-test"));
        });
    }

    #[test]
    fn a_subsession_opens_in_its_parents_overview() {
        assert_eq!(
            beside(&session("child", Some("lead"))),
            Some(Beside {
                parent: "lead".into(),
                node: "session:child".into(),
            })
        );
    }

    #[test]
    fn a_grandchild_opens_beside_its_direct_parent() {
        let target = beside(&session("grand", Some("child"))).unwrap();
        assert_eq!(target.parent, "child");
        assert_eq!(target.node, "session:grand");
    }

    #[test]
    fn a_top_session_a_side_chat_an_archived_one_and_a_self_link_have_nowhere_beside() {
        assert_eq!(beside(&session("lead", None)), None);
        let mut side = session("side", Some("lead"));
        side.side_chat = true;
        assert_eq!(beside(&side), None);
        let mut archived = session("child", Some("lead"));
        archived.archived = true;
        assert_eq!(beside(&archived), None);
        assert_eq!(beside(&session("loop", Some("loop"))), None);
    }

    #[test]
    fn a_node_names_its_session_and_back() {
        assert_eq!(session_of(&node_of("t_1")), Some("t_1"));
        assert_eq!(session_of("lead"), None);
        assert_eq!(session_of("session:"), None);
    }

    #[test]
    fn only_a_subsession_gets_stop_and_full_size() {
        let running = header_actions(AgentKind::Linked, true, true);
        assert_eq!(
            running,
            HeaderActions {
                stop: true,
                full_size: true,
            }
        );
        // Ended, or out of this computer's reach: no Stop, but it still opens full size.
        assert_eq!(
            header_actions(AgentKind::Linked, false, true),
            HeaderActions {
                stop: false,
                full_size: true,
            }
        );
        assert!(!header_actions(AgentKind::Linked, true, false).stop);
        for kind in [AgentKind::Lead, AgentKind::Subagent, AgentKind::Shell] {
            assert_eq!(header_actions(kind, true, true), HeaderActions::default(), "{kind:?}");
        }
    }
}
