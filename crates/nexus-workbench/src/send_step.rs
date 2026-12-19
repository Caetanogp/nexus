//! What a message sent to a session waits on before the workbench logs it (`wb:send_step`). The person's message can
//! wait seconds before its `User` row: for a first start or a revert, a plan-usage read, a stopping agent or the
//! checkpoints of the session's subsessions. The app shows the latest step on the session's now line until the row
//! lands. A step is told only when the message really waits on it, so a quick send tells nothing. Never stored.

use serde::{Deserialize, Serialize};

use crate::{Emit, Workbench};

/// A step a message to session `thread_id` waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendStep {
    pub thread_id: String,
    pub step: Step,
}

/// What the message waits on, in the order `send_logged` meets them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// The session's first start or a revert is under way: the message goes after it.
    Starting,
    /// The session is near a plan limit: the plan readings are read again before it may move.
    PlanUsage,
    /// The session's agent is stopping: the message goes to a fresh one (`settle`).
    Stopping,
    /// What `count` subsessions changed is still being measured, so their results go with the message.
    Subsessions { count: usize },
}

impl Workbench {
    /// Tells the windows that the message to `thread_id` waits on `step`.
    pub(crate) fn send_step(&self, thread_id: &str, step: Step) {
        self.inner.host.emit(Emit::SendStep(SendStep {
            thread_id: thread_id.to_string(),
            step,
        }));
    }
}
