//! A slash query can outlive its project, thread or harness process.

use std::path::PathBuf;

use gpui_kit::Task;
use nexus_workbench::code_skills::{Inventory, Target};
use nexus_workbench::event::{SessionAgent, Via};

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
    serial: u64,
    open: bool,
    pub task: Option<Task<()>>,
}

impl Discovery {
    pub fn needs_read(&self, context: &Context) -> bool {
        !self.open || self.context.as_ref() != Some(context)
    }

    pub fn begin(&mut self, context: Context) -> u64 {
        self.open = true;
        self.context = Some(context);
        self.inventory = None;
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub fn close(&mut self) {
        self.open = false;
        self.task = None;
    }

    pub fn invalidate(&mut self) {
        self.close();
        self.context = None;
        self.inventory = None;
    }

    pub fn finish(&mut self, serial: u64, current: Option<&Context>, inventory: Option<Inventory>) {
        if self.open && self.serial == serial && self.context.as_ref() == current {
            self.inventory = inventory;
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

    #[test]
    fn late_answers_cannot_fill_a_replaced_context_or_a_reopened_query() {
        let a = Context {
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
        };
        let mut b = a.clone();
        b.cwd = "/worktree".into();
        b.generation = Some("runtime-2".into());
        let mut state = Discovery::default();
        let result = |name: &str| {
            Some(Inventory {
                commands: None,
                skills: vec![name.into()],
            })
        };

        let first = state.begin(a.clone());
        assert!(!state.needs_read(&a));
        assert!(state.needs_read(&b));
        state.finish(first, Some(&b), result("old"));
        assert!(state.inventory(Some(&a)).is_none());
        let second = state.begin(b.clone());
        state.finish(first, Some(&b), result("old"));
        assert!(state.inventory(Some(&b)).is_none());
        state.finish(second, Some(&b), result("current"));
        assert_eq!(state.inventory(Some(&b)).unwrap().skills, ["current"]);
        assert!(state.inventory(Some(&a)).is_none());

        state.close();
        assert!(state.needs_read(&b));
        let third = state.begin(b.clone());
        state.finish(second, Some(&b), result("late"));
        assert!(state.inventory(Some(&b)).is_none());
        state.finish(third, Some(&b), result("reopened"));
        assert_eq!(state.inventory(Some(&b)).unwrap().skills, ["reopened"]);
    }
}
