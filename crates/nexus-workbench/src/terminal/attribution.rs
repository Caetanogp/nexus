//! Joins a sub-agent's tool event with the shared terminal request it describes.
//!
//! A late event attaches only when that request's recorded command is the tool's command.
//! A tool result drops a parent that is still pending, so a call that never reaches stage
//! cannot name a later command that reuses the request id.

use super::{MAX_COMMAND, MAX_ENTRIES, Registry, Terminals, text};
use crate::event::WbEvent;

/// A sub-agent `terminal_run` seen before the shared terminal records its command.
///
/// `call` is the tool-use id from the transcript. The matching tool result drops this entry.
/// `command` is the text the tool asked to run. Stage applies `parent` only when the command
/// it records is this text.
pub(super) struct PendingParent {
    pub(super) thread: String,
    request_id: String,
    command: String,
    call: String,
    pub(super) parent: String,
}

impl Registry {
    fn pending_at(&self, thread: &str, request_id: &str) -> Option<usize> {
        self.pending_parents
            .iter()
            .position(|pending| pending.thread == thread && pending.request_id == request_id)
    }

    /// The pending parent for this request when its command is the one stage is recording.
    pub(super) fn pending_parent(&self, thread: &str, request_id: &str, command: &str) -> Option<usize> {
        self.pending_at(thread, request_id)
            .filter(|&index| self.pending_parents[index].command == command)
    }

    fn drop_pending_call(&mut self, call: &str) {
        self.pending_parents.retain(|pending| pending.call != call);
    }
}

impl Terminals {
    pub(crate) fn observe_command_parent(&self, scope: &str, identity: &Option<String>, thread: &str, event: &WbEvent) {
        if let WbEvent::ToolResult { id, .. } = event {
            let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
            if registry.scope == scope && &registry.identity == identity {
                registry.drop_pending_call(id);
            }
            return;
        }
        let WbEvent::Tool {
            id,
            name,
            input,
            parent: Some(parent),
            ..
        } = event
        else {
            return;
        };
        if name != "mcp__nexus_app__terminal_run" {
            return;
        }
        // Claude's MCP `tools/call` does not carry the tool-use id in `_meta` (the stand-in sends the
        // name and arguments; the fixtures are transcripts). Join a late event on the command text.
        let Ok(request_id) = text(input, "request_id", 128) else {
            return;
        };
        let Ok(command) = text(input, "command", MAX_COMMAND) else {
            return;
        };
        let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if registry.scope != scope || &registry.identity != identity {
            return;
        }
        if let Some(entry) = registry
            .entries
            .iter()
            .find(|entry| entry.scope == scope && entry.thread == thread && entry.key == request_id)
        {
            let mut state = entry.state();
            if state.info.parent_agent_id.is_none() && state.info.command == command {
                state.info.parent_agent_id = Some(parent.clone());
                entry.persist_result(&state, "attributed");
            }
            return;
        }
        if registry.pending_at(thread, &request_id).is_some() {
            return;
        }
        if registry.pending_parents.len() >= MAX_ENTRIES {
            registry.pending_parents.pop_front();
        }
        registry.pending_parents.push_back(PendingParent {
            thread: thread.into(),
            request_id,
            command,
            call: id.clone(),
            parent: parent.clone(),
        });
    }
}
