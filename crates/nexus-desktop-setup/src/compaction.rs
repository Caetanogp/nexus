//! A code session's compaction (`/compact`) and the notice for one that failed.
//!
//! States, per open session (`CodeView::compaction`): `Idle -> Compacting` (the command was sent), `Compacting ->
//! Idle` (it worked) or `Compacting -> Failed` (the runtime refused it). `Failed -> Compacting` is Try again, which
//! sends the same instructions. `Failed -> Idle` is a new message or Dismiss.

use gpui_kit::assets::IconName as Lucide;

use crate::{Fix, SetupLine, Tone};

/// The notice's first sentence.
pub const FAILED: &str = "Couldn't compact the conversation.";

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Compacting {
        instructions: Option<String>,
    },
    Failed {
        instructions: Option<String>,
        /// The runtime's own words, when it gave any.
        detail: Option<String>,
    },
}

impl State {
    /// `Idle` or `Failed` to `Compacting`. False while one is running: the command must not go out twice.
    pub fn begin(&mut self, instructions: Option<String>) -> bool {
        match self {
            State::Compacting { .. } => false,
            State::Idle | State::Failed { .. } => {
                *self = State::Compacting { instructions };
                true
            }
        }
    }

    /// The runtime's answer: `Compacting` to `Idle` or `Failed`. Any other state has no command to answer.
    pub fn finish(&mut self, result: Result<(), String>) {
        match std::mem::take(self) {
            State::Compacting { instructions } => {
                if let Err(error) = result {
                    let detail = Some(error.trim().to_string()).filter(|text| !text.is_empty());
                    *self = State::Failed { instructions, detail };
                }
            }
            other @ (State::Idle | State::Failed { .. }) => *self = other,
        }
    }

    /// `Failed` to `Idle`: a new message, or Dismiss. A running compaction stays.
    pub fn clear(&mut self) {
        match self {
            State::Failed { .. } => *self = State::Idle,
            State::Idle | State::Compacting { .. } => {}
        }
    }

    /// The instructions Try again sends, while the session is `Failed`.
    pub fn retry_with(&self) -> Option<Option<String>> {
        match self {
            State::Failed { instructions, .. } => Some(instructions.clone()),
            State::Idle | State::Compacting { .. } => None,
        }
    }

    /// The runtime's words under a `Failed` state.
    pub fn failure(&self) -> Option<Option<&str>> {
        match self {
            State::Failed { detail, .. } => Some(detail.as_deref()),
            State::Idle | State::Compacting { .. } => None,
        }
    }
}

/// The notice: what failed, the runtime's words dimmed after it, Try again and Dismiss.
/// The Assistant's has no Dismiss: the server keeps its flag until a message or a compaction clears it.
pub fn failed_line(detail: Option<&str>, retry: Fix, dismiss: Option<Fix>) -> SetupLine {
    let mut line = SetupLine::new("compaction-failed", Lucide::X, FAILED)
        .tone(Tone::Failed)
        .fix("Try again", retry);
    if let Some(dismiss) = dismiss {
        line = line.fix("Dismiss", dismiss);
    }
    match detail {
        Some(detail) => line.why(detail.to_string()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn said(text: &str) -> Option<String> {
        Some(text.into())
    }

    #[test]
    fn idle_to_compacting() {
        let mut state = State::default();
        assert_eq!(state, State::Idle);
        assert!(state.begin(said("keep the design")));
        assert_eq!(
            state,
            State::Compacting {
                instructions: said("keep the design")
            }
        );
    }

    #[test]
    fn compacting_to_idle_on_success() {
        let mut state = State::default();
        state.begin(None);
        state.finish(Ok(()));
        assert_eq!(state, State::Idle);
    }

    #[test]
    fn compacting_to_failed_keeps_the_instructions_and_the_error() {
        let mut state = State::default();
        state.begin(said("x"));
        state.finish(Err(" The agent refused. ".into()));
        assert_eq!(
            state,
            State::Failed {
                instructions: said("x"),
                detail: said("The agent refused.")
            }
        );
        assert_eq!(state.failure(), Some(Some("The agent refused.")));
        let mut bare = State::default();
        bare.begin(None);
        bare.finish(Err("  ".into()));
        assert_eq!(
            bare,
            State::Failed {
                instructions: None,
                detail: None
            }
        );
    }

    #[test]
    fn try_again_resends_the_same_instructions_once() {
        let mut state = State::default();
        state.begin(said("x"));
        state.finish(Err("no".into()));
        assert_eq!(state.retry_with(), Some(said("x")));
        assert!(state.begin(said("x")));
        assert_eq!(
            state,
            State::Compacting {
                instructions: said("x")
            }
        );
        // While it runs: no second send, and no Try again to offer.
        assert!(!state.begin(said("x")));
        assert_eq!(state.retry_with(), None);
    }

    #[test]
    fn a_new_message_or_dismiss_returns_failed_to_idle() {
        let mut state = State::default();
        state.begin(None);
        state.finish(Err("no".into()));
        // A new message and Dismiss are both `clear`.
        state.clear();
        assert_eq!(state, State::Idle);
        assert_eq!(state.retry_with(), None);
    }

    #[test]
    fn clear_leaves_a_running_compaction_and_a_stale_answer_changes_nothing() {
        let mut state = State::default();
        state.begin(None);
        state.clear();
        assert_eq!(state, State::Compacting { instructions: None });
        let mut idle = State::default();
        idle.finish(Err("late".into()));
        assert_eq!(idle, State::Idle);
    }

    #[test]
    fn the_notice_names_the_failure_and_dims_the_runtime_text() {
        let line = failed_line(said("boom").as_deref(), Fix::act(|_, _| {}), Some(Fix::act(|_, _| {})));
        assert_eq!(line.key().as_ref(), "compaction-failed");
    }
}
