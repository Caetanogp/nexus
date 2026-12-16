//! The steps of a cloud session's start on its machine: what the host does between its boot and the session's first
//! turn, each with when it started and ended. The host records them ([`crate::cloud_setup`]) and answers them in
//! `wb_cloud_setup`'s `start`; the app reads them with [`StartSteps::from_setup`] and names the running step.
//!
//! Both ends change apart. An older app ignores `start`. An older host sends none, and a later version may change its
//! meaning: [`StartSteps::from_setup`] then answers None, and the app shows its one label as before.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The shape this code writes and reads.
pub const VERSION: u32 = 1;

/// One kind of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// Gateway's token, then the clone (or the refresh of the saved copy) and the project's other repositories.
    Code,
    /// The project's secrets, then its setup script.
    Setup,
    /// From the setup's end until the host has the session.
    Agent,
}

impl StepKind {
    /// The step's id on the wire. It never changes.
    pub fn id(self) -> &'static str {
        match self {
            StepKind::Code => "code",
            StepKind::Setup => "setup",
            StepKind::Agent => "agent",
        }
    }

    /// The key the app finds the step's words by.
    pub fn label(self) -> &'static str {
        match self {
            StepKind::Code => "getting_code",
            StepKind::Setup => "running_setup",
            StepKind::Agent => "starting_agent",
        }
    }
}

/// One step, in Unix milliseconds on the machine's clock. `finished_at` is None while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartStep {
    pub id: String,
    pub label: String,
    pub started_at: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
}

impl StartStep {
    /// How long it took, or has taken by `now` on the machine's clock.
    pub fn took_ms(&self, now: i64) -> i64 {
        (self.finished_at.unwrap_or(now) - self.started_at).max(0)
    }
}

/// The start's steps so far, in order. At most the last one runs; one that has not started is not listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSteps {
    pub version: u32,
    /// The machine's clock when it answered: a running step's time counts from here, never from the app's clock.
    pub now: i64,
    pub steps: Vec<StartStep>,
}

impl StartSteps {
    /// The steps in `wb_cloud_setup`'s answer. None when the host says none, or in a shape this code does not know.
    pub fn from_setup(answer: &Value) -> Option<StartSteps> {
        let steps: StartSteps = serde_json::from_value(answer.get("start")?.clone()).ok()?;
        (steps.version == VERSION && !steps.steps.is_empty()).then_some(steps)
    }

    /// The step that runs now.
    pub fn running(&self) -> Option<&StartStep> {
        self.steps.last().filter(|step| step.finished_at.is_none())
    }
}

/// The steps as the host records them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Record(Vec<StartStep>);

impl Record {
    /// Starts `kind` at `now`, which ends the step before it. A step that runs already goes on. A step run again (Try
    /// again) replaces its earlier run and what followed it.
    pub(crate) fn begin(&mut self, kind: StepKind, now: i64) {
        if let Some(at) = self.0.iter().position(|step| step.id == kind.id()) {
            if at + 1 == self.0.len() && self.0[at].finished_at.is_none() {
                return;
            }
            self.0.truncate(at);
        }
        self.end(now);
        self.0.push(StartStep {
            id: kind.id().into(),
            label: kind.label().into(),
            started_at: now,
            finished_at: None,
        });
    }

    /// Ends the step that runs. Whether one did.
    pub(crate) fn end(&mut self, now: i64) -> bool {
        match self.0.last_mut().filter(|step| step.finished_at.is_none()) {
            Some(step) => {
                step.finished_at = Some(now);
                true
            }
            None => false,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What the host answers at `now`. None when it recorded nothing.
    pub(crate) fn answer(&self, now: i64) -> Option<StartSteps> {
        (!self.is_empty()).then(|| StartSteps {
            version: VERSION,
            now,
            steps: self.0.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_step_ends_the_one_before_it_and_a_repeat_replaces_what_followed() {
        let mut record = Record::default();
        record.begin(StepKind::Code, 10);
        record.begin(StepKind::Code, 15);
        record.begin(StepKind::Setup, 30);
        assert!(record.end(50));
        assert!(!record.end(60), "nothing runs");
        let failed = record.answer(70).expect("steps");
        assert_eq!(failed.running(), None);
        assert_eq!(failed.steps[0].took_ms(70), 20);

        // Try again runs the setup alone: the code's step stays as it was.
        record.begin(StepKind::Setup, 100);
        let again = record.answer(130).expect("steps");
        assert_eq!(again.steps.len(), 2);
        assert_eq!(again.steps[0].finished_at, Some(30));
        assert_eq!(again.running().map(|step| step.took_ms(again.now)), Some(30));
    }

    #[test]
    fn the_app_reads_what_the_host_answers_and_falls_back_on_the_rest() {
        let mut record = Record::default();
        record.begin(StepKind::Code, 10);
        let said = record.answer(20).expect("steps");
        let answer = json!({ "state": "cloning", "start": said });
        assert_eq!(
            answer["start"],
            json!({ "version": 1, "now": 20, "steps": [
                { "id": "code", "label": "getting_code", "startedAt": 10, "finishedAt": null }
            ] })
        );
        assert_eq!(StartSteps::from_setup(&answer), Some(said));

        let with = |start: Value| StartSteps::from_setup(&json!({ "state": "cloning", "start": start }));
        assert_eq!(
            StartSteps::from_setup(&json!({ "state": "cloning" })),
            None,
            "an older host"
        );
        assert_eq!(with(Value::Null), None);
        assert_eq!(
            with(json!({ "version": 2, "now": 1, "steps": [{ "id": "x", "label": "x", "startedAt": 1 }] })),
            None
        );
        assert_eq!(with(json!({ "version": 1, "now": 1, "steps": [] })), None);
        // A field a later host adds is no error.
        let more = with(json!({ "version": 1, "now": 1, "extra": true,
            "steps": [{ "id": "code", "label": "getting_code", "startedAt": 1, "detail": "x" }] }));
        assert!(more.is_some_and(|steps| steps.running().is_some()));
    }
}
