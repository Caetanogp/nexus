//! Sub-agents in a Code transcript, as the Nexus app shows them (`tool-view.tsx`'s `AgentRow`, `work-run.tsx`'s
//! `AgentBody`). Where each block goes is `nexus_workbench::subagent`'s rule; how each sub-agent stands is the shared
//! agent tree's (`crew_fold`). This file turns both into the transcript's flat list of blocks.

use std::collections::HashMap;

use nexus_workbench::crew_fold::{self, Crew};
use nexus_workbench::event::{SessionAgent, StoredEvent, WbEvent};
use nexus_workbench::subagent::{Flat, Nest};

use super::Block;
/// The rows and the words they show live in the models crate; this path keeps them where they were.
pub use crate::models::subagent_rows::{
    AgentEnd, AgentRow, Mark, NARROW_BELOW, group_split, group_summary, more_line, policy_of, span_label,
};

/// The session's agent tree, from the transcript's events.
pub(super) fn crew(events: &[(i64, i64, WbEvent)]) -> Crew {
    let stored: Vec<StoredEvent> = events
        .iter()
        .map(|(seq, at, event)| StoredEvent {
            thread_id: String::new(),
            seq: *seq,
            at: *at,
            event: event.clone(),
        })
        .collect();
    // Only the controls and the lead's name read the agent; a sub-agent's status and steps do not.
    crew_fold::fold_crew(&stored, SessionAgent::Claude)
}

pub(super) fn flatten_at(nest: Nest<(i64, Block)>) -> (Vec<Block>, Vec<i64>) {
    flatten_entries(nest.flatten())
}

fn flatten_entries(entries: impl IntoIterator<Item = Flat<(i64, Block)>>) -> (Vec<Block>, Vec<i64>) {
    let mut starts = Vec::new();
    let mut rows: HashMap<String, (usize, AgentEnd)> = HashMap::new();
    let mut out: Vec<Block> = Vec::new();
    for item in entries {
        match item {
            Flat::Entry {
                path,
                entry: (seq, entry),
            } => {
                if let Block::Agent(row) = &entry {
                    let end = AgentEnd {
                        call_id: row.call_id.clone(),
                        running: row.running(),
                        empty: true,
                        outcome: row.outcome.clone(),
                    };
                    rows.insert(row.call_id.clone(), (out.len(), end));
                }
                out.push(wrap(path, entry));
                starts.push(seq);
            }
            Flat::End { path, call } => {
                let Some((at, mut end)) = rows.remove(&call) else {
                    continue;
                };
                end.empty = at + 1 == out.len();
                out.push(wrap(path, Block::AgentEnd(Box::new(end))));
                starts.push(i64::MAX);
            }
        }
    }
    (out, starts)
}

fn wrap(path: Vec<String>, block: Block) -> Block {
    if path.is_empty() {
        block
    } else {
        Block::Inside {
            path,
            block: Box::new(block),
        }
    }
}

#[cfg(test)]
mod tests;
