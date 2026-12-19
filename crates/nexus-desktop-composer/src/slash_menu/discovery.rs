//! A slash query can outlive its project, thread or harness process.
//!
//! A read can start an agent process on the execution host, so one answer serves every "/" typed in the same context
//! for [`FRESH`]. Typing "/" again after that shows the kept answer at once and reads again behind it. A failed read
//! waits out the same time, so a broken harness never starts a process per keystroke.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::Task;
use nexus_workbench::code_skills::{Inventory, Target};
use nexus_workbench::event::{SessionAgent, Via};

/// How long an answer, or a failed read, stands before the next "/" reads again.
pub const FRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub target: Target,
    pub agent: SessionAgent,
    pub via: Via,
    pub scope: Option<String>,
    pub project: String,
    pub cwd: PathBuf,
    pub machine: Option<String>,
    pub generation: Option<String>,
    pub account: Option<String>,
    pub provider: Option<nexus_workbench::provider::InstanceId>,
    /// Distinguishes a new composer from a draft being admitted as a session.
    pub draft: Option<String>,
    pub live: bool,
}

#[derive(Default)]
pub struct Discovery {
    context: Option<Context>,
    inventory: Option<Inventory>,
    /// When the last read for `context` started.
    read_at: Option<Instant>,
    serial: u64,
    pending: bool,
    pub task: Option<Task<()>>,
}

impl Discovery {
    pub fn needs_read(&self, context: &Context) -> bool {
        self.needs_read_at(context, Instant::now())
    }

    fn needs_read_at(&self, context: &Context, now: Instant) -> bool {
        if self.context.as_ref() != Some(context) {
            return true;
        }
        !self.pending
            && self
                .read_at
                .is_none_or(|read_at| now.saturating_duration_since(read_at) >= FRESH)
    }

    pub fn begin(&mut self, context: Context) -> u64 {
        self.begin_at(context, Instant::now())
    }

    fn begin_at(&mut self, context: Context, now: Instant) -> u64 {
        // The same context keeps showing its last answer while the new read runs.
        if self.context.as_ref() != Some(&context) {
            self.inventory = None;
        }
        self.context = Some(context);
        self.pending = true;
        self.read_at = Some(now);
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    /// A failed read (`None`) keeps the context's last answer.
    pub fn finish(&mut self, serial: u64, current: Option<&Context>, inventory: Option<Inventory>) {
        if self.serial != serial {
            return;
        }
        self.pending = false;
        self.task = None;
        if self.context.as_ref() == current
            && let Some(inventory) = inventory
        {
            self.inventory = Some(inventory);
        }
    }

    pub fn inventory(&self, current: Option<&Context>) -> Option<&Inventory> {
        (self.context.as_ref() == current)
            .then_some(self.inventory.as_ref())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            target: Target::Project {
                project_id: "project".into(),
                agent: SessionAgent::Codex,
                via: Via::Subscription,
            },
            agent: SessionAgent::Codex,
            via: Via::Subscription,
            scope: Some("|".into()),
            project: "project".into(),
            cwd: "/project".into(),
            machine: None,
            generation: None,
            account: None,
            provider: None,
            draft: None,
            live: false,
        }
    }

    fn result(name: &str) -> Option<Inventory> {
        Some(Inventory {
            commands: None,
            skills: vec![name.into()],
            ..Inventory::default()
        })
    }

    #[test]
    fn late_answers_cannot_fill_a_replaced_context() {
        let a = context();
        let mut b = a.clone();
        b.cwd = "/worktree".into();
        b.generation = Some("runtime-2".into());
        let mut state = Discovery::default();

        let first = state.begin(a.clone());
        assert!(!state.needs_read(&a));
        assert!(state.needs_read(&b));
        state.finish(first, Some(&b), result("old"));
        assert!(state.inventory(Some(&a)).is_none());
        let second = state.begin(b.clone());
        state.finish(first, Some(&b), result("old"));
        assert!(state.inventory(Some(&b)).is_none());
        state.finish(second, Some(&b), result("current"));
        assert_eq!(state.inventory(Some(&b)).expect("answer").skills, ["current"]);
        assert!(state.inventory(Some(&a)).is_none());

        // Back to `a`: nothing of `b` shows while `a` is read again.
        let third = state.begin(a.clone());
        assert!(state.inventory(Some(&a)).is_none());
        state.finish(second, Some(&a), result("late"));
        assert!(state.inventory(Some(&a)).is_none());
        state.finish(third, Some(&a), result("a"));
        assert_eq!(state.inventory(Some(&a)).expect("answer").skills, ["a"]);
    }

    #[test]
    fn one_read_serves_every_slash_until_it_is_stale_and_then_refreshes_behind_the_kept_answer() {
        let a = context();
        let start = Instant::now();
        let mut state = Discovery::default();

        let first = state.begin_at(a.clone(), start);
        // A pending read is never started twice, however many times "/" is typed.
        assert!(!state.needs_read_at(&a, start + FRESH * 2));
        state.finish(first, Some(&a), result("fixture"));
        assert!(!state.needs_read_at(&a, start + FRESH / 2));
        assert!(state.needs_read_at(&a, start + FRESH));

        let second = state.begin_at(a.clone(), start + FRESH);
        assert_eq!(state.inventory(Some(&a)).expect("kept").skills, ["fixture"]);
        state.finish(second, Some(&a), result("added"));
        assert_eq!(state.inventory(Some(&a)).expect("fresh").skills, ["added"]);
    }

    #[test]
    fn a_failed_read_keeps_the_last_answer_and_waits_before_trying_again() {
        let a = context();
        let start = Instant::now();
        let mut state = Discovery::default();

        let first = state.begin_at(a.clone(), start);
        state.finish(first, Some(&a), result("fixture"));
        let second = state.begin_at(a.clone(), start + FRESH);
        state.finish(second, Some(&a), None);
        assert_eq!(state.inventory(Some(&a)).expect("kept").skills, ["fixture"]);
        assert!(!state.needs_read_at(&a, start + FRESH + FRESH / 2));
        assert!(state.needs_read_at(&a, start + FRESH * 2));
    }

    #[test]
    fn settings_changes_drop_everything() {
        let a = context();
        let mut state = Discovery::default();
        let first = state.begin(a.clone());
        state.finish(first, Some(&a), result("fixture"));
        state.invalidate();
        assert!(state.inventory(Some(&a)).is_none());
        assert!(state.needs_read(&a));
    }
}
