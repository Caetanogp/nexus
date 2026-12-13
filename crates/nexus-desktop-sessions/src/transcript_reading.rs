//! What a Code session's transcript says once read, apart from how it is drawn: where each sub-agent sits and how
//! deep a block shows when one is focused, whether a message was read, what a restore puts back in the composer and
//! says about the files, how an older page shifts the list, and what "Implement in a new session" asks the runner.

use std::collections::{BTreeMap, HashMap};

use nexus_workbench::api::UpdateArgs;
use nexus_workbench::event::TurnStatus;

use crate::code::{Block, MOVED_ON};

/// The session whose plan went to a new session ("Implement in a new session", `plan-card.tsx`'s
/// `implementElsewhere`): its id, the plan's request, and the new session's title.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedFrom {
    pub thread: String,
    pub request: String,
    pub title: String,
}

/// Where a sub-agent sits in the blocks: its row's index, its end's, and whether it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentAt {
    pub row: usize,
    pub end: usize,
    pub running: bool,
}

/// Whether `block` draws, and at what depth, when the transcript shows sub-agent `focus`'s part only (None: the whole
/// session). `open`: whether a sub-agent's row is open. The focused agent's own row is the lead's message to it, at 0.
pub fn place_in_focus(block: &Block, focus: Option<&str>, open: impl Fn(&str) -> bool) -> Option<usize> {
    let path = block.path();
    let Some(focus) = focus else {
        return path.iter().all(|call| open(call)).then_some(path.len());
    };
    if matches!(block.inner(), Block::Agent(row) if row.call_id == focus) {
        return Some(0);
    }
    let at = path.iter().position(|call| call == focus)?;
    path[at + 1..]
        .iter()
        .all(|call| open(call))
        .then_some(path.len() - at - 1)
}

/// Every sub-agent in `blocks`, by its call.
pub fn agents_at(blocks: &[Block]) -> HashMap<String, AgentAt> {
    let mut agents: HashMap<String, AgentAt> = HashMap::new();
    for (ix, block) in blocks.iter().enumerate() {
        match block.inner() {
            Block::Agent(row) => {
                agents.insert(
                    row.call_id.clone(),
                    AgentAt {
                        row: ix,
                        end: ix,
                        running: row.running(),
                    },
                );
            }
            Block::AgentEnd(end) => {
                if let Some(at) = agents.get_mut(&end.call_id) {
                    at.end = ix;
                }
            }
            _ => {}
        }
    }
    agents
}

/// How many blocks an older page put above the ones shown (`old`), now read as `new`. The first block shown can take
/// in older events, and the last can grow, so the blocks between them find where `old` sits in `new`.
pub fn older_blocks(old: &[Block], new: &[Block]) -> usize {
    let added = new.len().saturating_sub(old.len());
    let window = old.len().saturating_sub(2).min(4);
    if window == 0 {
        return added;
    }
    let inner = &old[1..1 + window];
    // The match nearest where it would be with nothing appended, in case a block repeats.
    (0..new.len())
        .filter(|&at| new.get(at + 1..at + 1 + window) == Some(inner))
        .min_by_key(|&at| at.abs_diff(added))
        .unwrap_or(added)
}

/// Whether a session on `machine` (None: this computer) offers Run on its shell blocks: this computer's, and an SSH
/// server's whose host shares its sessions' commands (`terminal` in its hello), where Run uses the server's Commands. A
/// cloud machine's never: its host refuses the shared terminal to a client that Gateway relays.
pub fn run_offered(
    machine: Option<&str>,
    is_cloud: impl Fn(&str) -> bool,
    shares_commands: impl Fn(&str) -> bool,
) -> bool {
    machine.is_none_or(|machine| !is_cloud(machine) && shares_commands(machine))
}

/// Where a message the person sent stands with the agent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Receipt {
    /// In the transcript, not read yet.
    Sent,
    /// Read, at that time when the agent said so. An agent that never says (the Nexus agent, older logs) read it
    /// once it answered after it.
    Read(Option<i64>),
}

/// Message `seq`'s receipt: read when the agent said so (`code::Transcript::reads`) or answered after it.
pub fn receipt_of(seq: i64, reads: &BTreeMap<i64, i64>, blocks: &[Block]) -> Receipt {
    if let Some(at) = reads.get(&seq) {
        return Receipt::Read(Some(*at));
    }
    let answered = blocks
        .iter()
        .skip_while(|block| !matches!(block, Block::User { seq: at, .. } if *at == seq))
        .skip(1)
        .any(|block| {
            matches!(
                block,
                Block::Text(_)
                    | Block::Thinking(..)
                    | Block::Tool { .. }
                    | Block::Turn {
                        status: TurnStatus::Completed,
                        ..
                    }
            )
        });
    if answered { Receipt::Read(None) } else { Receipt::Sent }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoredPrompt {
    pub seq: i64,
    pub text: String,
    pub images: Vec<nexus_workbench::event::Image>,
}

/// The first of the person's messages after the turn ending at event `turn` that a restore undoes, to put back in the
/// composer (`edit-prompt.ts`'s `promptAfter`); none from a linked session or already undone.
pub fn prompt_after(blocks: &[Block], turn: i64) -> Option<RestoredPrompt> {
    blocks.iter().find_map(|block| match block {
        Block::User {
            seq,
            text,
            from: None,
            rewound: false,
            image_data,
            ..
        } if *seq > turn && (!text.trim().is_empty() || !image_data.is_empty()) => Some(RestoredPrompt {
            seq: *seq,
            text: text.clone(),
            images: image_data.clone(),
        }),
        _ => None,
    })
}

/// "Restore to here"'s line: what the restore would do to the files (`revert.ts`'s `revertQuestion`).
pub fn restore_question(files: u32) -> String {
    match files {
        0 => "The files are already as they were after this turn. The turns after it stay here, dimmed, and the agent \
              moves on without them."
            .into(),
        1 => "1 file will change back to its version from this turn. The turns after it stay here, dimmed, and the \
              agent moves on without them."
            .into(),
        files => format!(
            "{files} files will change back to their version from this turn. The turns after it stay here, dimmed, \
             and the agent moves on without them."
        ),
    }
}

/// The new session's first message (`implementPrompt`): the plan, said to be approved, so the agent starts on it.
pub fn implement_prompt(plan: &str) -> String {
    format!(
        "Implement this plan. It was made and approved in an earlier session.\n\n{}",
        plan.trim()
    )
}

/// What the runner is asked once the new session `id` exists: its title, then the planning session told to stop.
#[derive(Debug)]
pub enum MovedOnCall {
    Title(UpdateArgs),
    Stop {
        thread: String,
        request: String,
        message: String,
    },
}

pub fn moved_on(id: &str, moved: MovedFrom) -> Vec<MovedOnCall> {
    vec![
        MovedOnCall::Title(UpdateArgs {
            thread_id: id.to_string(),
            title: Some(moved.title),
            ..UpdateArgs::default()
        }),
        MovedOnCall::Stop {
            thread: moved.thread,
            request: moved.request,
            message: MOVED_ON.to_string(),
        },
    ]
}

/// A missing session is conclusive only after the overview loads and remote starts settle.
pub fn missing_session(loaded: bool, found: bool, draft: bool, connecting: bool) -> bool {
    loaded && !found && !draft && !connecting
}

#[cfg(test)]
mod run_tests {
    use super::run_offered;

    #[test]
    fn run_shows_here_and_on_a_server_that_shares_its_commands_never_on_a_cloud_machine() {
        let is_cloud = |machine: &str| machine == "m_cloud";
        let shares = |machine: &str| machine != "m_old";
        assert!(run_offered(None, is_cloud, shares), "this computer");
        assert!(run_offered(Some("m_server"), is_cloud, shares), "a server's Commands");
        assert!(
            !run_offered(Some("m_old"), is_cloud, shares),
            "a host without the shared terminal"
        );
        assert!(!run_offered(Some("m_cloud"), is_cloud, shares), "a cloud machine");
    }
}

#[cfg(test)]
mod missing_tests {
    use super::missing_session;
    #[test]
    fn missing_state_waits_for_sources_and_preserves_drafts_and_existing_sessions() {
        assert!(missing_session(true, false, false, false));
        assert!(!missing_session(false, false, false, false));
        assert!(!missing_session(true, true, false, false));
        assert!(!missing_session(true, false, true, false));
        assert!(!missing_session(true, false, false, true));
    }
}
