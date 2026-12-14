//! The tool requests waiting above a Code session's composer, and which one is open. Every decision targets its
//! original request. The app draws the queue and sends the answers (`workspace/permission_queue.rs`).

use std::collections::{HashMap, HashSet};

use gpui_kit::ScrollHandle;
use nexus_desktop_models::agent_questions::{PLAN_TOOL, QUESTION_TOOL};
use nexus_desktop_models::permission_rules::tool_request;
use nexus_desktop_sessions::code::Block;

/// The tool requests waiting on the person, and which one is open.
#[derive(Default)]
pub struct PermissionQueue {
    pub open: Option<String>,
    /// Requests whose answer is on its way.
    busy: HashSet<String>,
    settled: HashSet<String>,
    seen: HashSet<String>,
    errors: HashMap<String, String>,
    initialized: bool,
    pub collapsed: bool,
    pub reviewing: bool,
    /// The pane is too short for an open card (set by the drawing).
    pub compact: std::cell::Cell<bool>,
    pub keep_focus: bool,
    /// "Deny with a reason…" opened the reason field under the open request; TR-X2: the reason follows Deny.
    pub noting: bool,
    /// The list of requests while reviewing.
    pub scroll: ScrollHandle,
}

impl PermissionQueue {
    pub fn pending<'a>(&self, blocks: &'a [Block]) -> Vec<&'a Block> {
        blocks
            .iter()
            .filter(|block| tool_request(block).is_some_and(|id| !self.settled.contains(id)))
            .collect()
    }

    pub fn selected<'a>(&self, blocks: &'a [Block]) -> Option<&'a Block> {
        if self.collapsed || (self.compact.get() && !self.reviewing) {
            return None;
        }
        self.pending(blocks)
            .into_iter()
            .find(|block| tool_request(block) == self.open.as_deref())
    }

    /// Questions and plans retain their existing dock priority over tool decisions.
    pub fn current<'a>(&self, blocks: &'a [Block]) -> Option<&'a Block> {
        match nexus_desktop_sessions::code::pending_approval(blocks) {
            Some(block @ Block::Approval { tool, .. }) if tool == QUESTION_TOOL || tool == PLAN_TOOL => Some(block),
            _ => self.selected(blocks),
        }
    }

    pub fn follow(&mut self, blocks: &[Block]) {
        let before = self.open.clone();
        let ids: HashSet<_> = blocks.iter().filter_map(tool_request).map(str::to_owned).collect();
        self.busy.retain(|id| ids.contains(id));
        self.settled.retain(|id| ids.contains(id));
        self.errors.retain(|id, _| ids.contains(id));
        let pending = self.pending(blocks);
        // A request that just arrived opens when none is open; one the person closed stays closed.
        let arrived = pending
            .iter()
            .filter_map(|block| tool_request(block))
            .find(|id| !self.seen.contains(*id))
            .map(str::to_owned);
        self.seen = pending
            .iter()
            .filter_map(|block| tool_request(block))
            .map(str::to_owned)
            .collect();
        if self.initialized
            && self.open.is_none()
            && let Some(id) = arrived
        {
            self.open = Some(id);
        } else if !self.initialized
            || self
                .open
                .as_deref()
                .is_some_and(|id| !pending.iter().any(|block| tool_request(block) == Some(id)))
        {
            self.open = pending.first().and_then(|block| tool_request(block)).map(str::to_owned);
        }
        self.initialized = !pending.is_empty();
        if self.open != before {
            self.noting = false;
        }
        if !self.initialized {
            self.reviewing = false;
            self.keep_focus = false;
        }
    }

    /// Start answering `id`: false when it is not pending or already on its way.
    pub fn begin(&mut self, blocks: &[Block], id: &str) -> bool {
        if !self.pending(blocks).iter().any(|block| tool_request(block) == Some(id)) {
            return false;
        }
        if !self.busy.insert(id.to_string()) {
            return false;
        }
        self.errors.remove(id);
        true
    }

    /// The answer to `id` landed (or failed, with why).
    pub fn finish(&mut self, id: String, result: Result<(), String>) {
        self.keep_focus = true;
        self.busy.remove(&id);
        match result {
            Ok(()) => {
                self.settled.insert(id);
                self.noting = false;
            }
            Err(error) => {
                self.errors.insert(id, error);
            }
        }
    }

    /// Whether the answer to `id` is on its way.
    pub fn is_busy(&self, id: &str) -> bool {
        self.busy.contains(id)
    }

    /// Why the last answer to `id` failed.
    pub fn error(&self, id: &str) -> Option<&String> {
        self.errors.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_workbench::event::Decision;
    use serde_json::json;
    fn request(id: &str, command: &str) -> Block {
        Block::Approval {
            request_id: id.into(),
            tool: "Bash".into(),
            summary: command.into(),
            description: None,
            input: json!({"command":command,"cwd":"/work"}),
            suggestions: vec![],
            answer: None,
            moved: false,
            message: None,
        }
    }
    #[test]
    fn decisions_remain_bound_to_the_original_request() {
        let mut queue = PermissionQueue::default();
        let blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 2);
        assert!(queue.begin(&blocks, "one"));
        assert!(!queue.begin(&blocks, "one"));
        assert!(!queue.begin(&blocks, "missing"));
        queue.finish("one".into(), Ok(()));
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("two"));
        assert!(!queue.begin(&blocks, "one"));
    }
    #[test]
    fn failed_and_cancelled_requests_do_not_resolve_other_rows() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        assert!(queue.begin(&blocks, "one"));
        queue.finish("one".into(), Err("offline".into()));
        assert!(queue.begin(&blocks, "one"));
        if let Block::Approval { answer, .. } = &mut blocks[0] {
            *answer = Some(Decision::Deny)
        }
        queue.follow(&blocks);
        assert!(!queue.begin(&blocks, "one"));
        assert_eq!(queue.open.as_deref(), Some("two"));
    }
    #[test]
    fn questions_and_plans_stay_outside_the_tool_queue() {
        let mut question = request("question", "");
        if let Block::Approval { tool, .. } = &mut question {
            *tool = QUESTION_TOOL.into();
        }
        let mut plan = request("plan", "");
        if let Block::Approval { tool, .. } = &mut plan {
            *tool = PLAN_TOOL.into();
        }
        let blocks = vec![request("command", "echo hello"), question, plan];
        let mut queue = PermissionQueue::default();
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("command"));
        assert!(matches!(queue.current(&blocks), Some(Block::Approval { tool, .. }) if tool == PLAN_TOOL));
        assert!(matches!(queue.current(&blocks[..2]), Some(Block::Approval { tool, .. }) if tool == QUESTION_TOOL));
        assert!(
            matches!(queue.current(&blocks[..1]), Some(Block::Approval { request_id, .. }) if request_id == "command")
        );
        queue.open = None;
        queue.follow(&blocks);
        assert!(queue.selected(&blocks).is_none(), "a collapsed request stays collapsed");
    }

    #[test]
    fn a_new_request_opens_when_none_is_open() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one")];
        queue.follow(&blocks);
        queue.open = None;
        queue.follow(&blocks);
        assert_eq!(queue.open, None, "a request the person closed stays closed");
        blocks.push(request("two", "echo two"));
        queue.follow(&blocks);
        assert_eq!(queue.open.as_deref(), Some("two"));
    }

    #[test]
    fn collapsed_group_preserves_requests_without_exposing_hidden_approval_keys() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one")];
        queue.follow(&blocks);
        queue.collapsed = true;
        blocks.push(request("two", "echo two"));
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 2);
        assert!(queue.current(&blocks).is_none());
        assert_eq!(queue.open.as_deref(), Some("one"));
        queue.collapsed = false;
        queue.compact.set(true);
        assert!(
            queue.current(&blocks).is_none(),
            "short panes must not approve hidden requests"
        );
        queue.reviewing = true;
        assert!(
            queue.current(&blocks).is_some(),
            "full-height review restores the existing request"
        );
    }

    #[test]
    fn settling_a_request_preserves_group_collapse_and_does_not_arm_next_focus() {
        let mut queue = PermissionQueue::default();
        let blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        queue.collapsed = true;
        queue.finish("one".into(), Ok(()));
        queue.follow(&blocks);
        assert!(queue.collapsed);
        assert!(queue.keep_focus);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("two"));
        assert!(queue.selected(&blocks).is_none());
    }
}
