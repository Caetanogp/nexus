//! A sub-agent's row in a Code transcript and the end of its open body (`tool-view.tsx`'s `AgentRow`, `work-run.tsx`'s
//! `AgentBody`): what the app's `code/subagents.rs` makes from the agent tree, and the words its rows show.

use nexus_workbench::crew_fold::{AgentNode, AgentStatus, StatusSource};
use nexus_workbench::subagent::AgentCall;
use serde_json::Value;

/// A sub-agent's row: what it does, its type, how it stands and how many steps it took.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    /// Its Task or Agent call: the key its row opens by.
    pub call_id: String,
    /// What it does (its description, else its prompt's first line); empty when it has neither.
    pub title: String,
    /// Its type ("Explore").
    pub role: Option<String>,
    /// What it was asked: its view shows it, and Find searches it.
    pub prompt: Option<String>,
    pub status: AgentStatus,
    pub policy: Option<String>,
    /// Tool calls in its whole subtree: its own sub-agents' count too.
    pub steps: u64,
    /// What it does now, while it works.
    pub activity: Option<String>,
    /// What it cost, when its agent reports it.
    pub cost_usd: Option<f64>,
    /// What it handed back: its own summary once it ended, else its call's result. None while it runs, and for a
    /// background agent's launch receipt.
    pub outcome: Option<String>,
    /// The model it runs on, when its agent says.
    pub model: Option<String>,
    /// The branch it works on. No source yet: the agent tree carries none, so the group card's branch column stays empty.
    pub branch: Option<String>,
    /// When it started and, once it ended, when (ms), and its run time when its agent reported it.
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<u64>,
    /// It runs past its call (a background agent): its call's result is a launch receipt.
    receipt: bool,
    /// The agent tree knows it, so its status is the tree's.
    tracked: bool,
}

impl AgentRow {
    /// The row of call `id` with `input`, standing as `node` (its node in the agent tree) says.
    pub fn of(id: &str, input: &Value, node: Option<&AgentNode>) -> AgentRow {
        let call = AgentCall::of(input);
        AgentRow {
            call_id: id.to_string(),
            title: call.title,
            role: call.role,
            prompt: call.prompt,
            status: node.map_or(AgentStatus::Running, |node| node.status),
            policy: node
                .and_then(|node| policy_of(node.status, node.reason.as_deref()))
                .map(str::to_string),
            steps: node.map_or(0, |node| node.steps),
            activity: node.and_then(|node| node.last.as_ref()).map(|last| last.text.clone()),
            cost_usd: node.and_then(|node| node.cost_usd).filter(|cost| *cost > 0.),
            // Its own words once it ended, when it reported them.
            outcome: node
                .filter(|node| !node.status.is_live() && node.status_source == StatusSource::Reported)
                .and_then(|node| node.summary.clone()),
            model: node
                .and_then(|node| node.model.clone())
                .filter(|model| !model.is_empty()),
            branch: None,
            started_at: node.map_or(0, |node| node.started_at),
            ended_at: node.and_then(|node| node.ended_at),
            duration_ms: node.and_then(|node| node.duration_ms),
            receipt: node.and_then(|node| node.backgrounded).unwrap_or(false),
            tracked: node.is_some(),
        }
    }

    /// Its call's result landed. A background agent's launch receipt is no result.
    pub fn ended(&mut self, output: String, is_error: bool) {
        if self.outcome.is_none() && !self.receipt {
            self.outcome = Some(output).filter(|output| !output.trim().is_empty());
        }
        if !self.tracked {
            self.status = if is_error {
                AgentStatus::Failed
            } else {
                AgentStatus::Done
            };
        }
    }

    /// Running, needing the person or waiting.
    pub fn running(&self) -> bool {
        self.status.is_live()
    }

    /// The line after its name: what it does now while it works, else its type.
    pub fn aside(&self) -> Option<&str> {
        match self.status {
            AgentStatus::Running | AgentStatus::Waiting => self.activity.as_deref().or(self.role.as_deref()),
            _ => self.role.as_deref(),
        }
    }

    /// Its cost when its agent reports one, else how many steps it took (`AgentRow`'s `meta`).
    pub fn meta(&self) -> Option<String> {
        match (self.cost_usd, self.steps) {
            (Some(cost), _) => Some(nexus_desktop_ui::format::usd_ungrouped(cost)),
            (None, 0) => None,
            (None, 1) => Some("1 step".into()),
            (None, steps) => Some(format!("{steps} steps")),
        }
    }
}

/// The canon's marks: shape says the state, not hue (`nexus-desktop-ui`, which draws them).
pub use nexus_desktop_ui::palette::Mark;

/// Agents the group card lists before "+N more" (a proposed default).
pub const GROUP_ROWS: usize = 4;
/// Below this width (px) the group card's rows drop the branch column.
pub const NARROW_BELOW: f32 = 560.;

impl AgentRow {
    /// Its mark. Waiting (the lead between turns while its agents work) reads as running, and idle as queued.
    pub fn mark(&self) -> Mark {
        match self.status {
            AgentStatus::Running | AgentStatus::Waiting => Mark::Running,
            AgentStatus::Needs => Mark::Needs,
            AgentStatus::Idle => Mark::Idle,
            AgentStatus::Done => Mark::Done,
            AgentStatus::Failed => Mark::Failed,
            AgentStatus::Stopped => Mark::Stopped,
        }
    }

    /// Its state word, the canon's: Running, Needs you, Queued, Done, Failed, Stopped. A refusal by a rule is Blocked.
    pub fn state_word(&self) -> &'static str {
        if self.policy.is_some() {
            return "Blocked";
        }
        match self.mark() {
            Mark::Running => "Running",
            Mark::Needs => "Needs you",
            Mark::Idle => "Queued",
            Mark::Done => "Done",
            Mark::Failed => "Failed",
            Mark::Stopped => "Stopped",
        }
    }

    /// The group row's now-line: what it does while it runs, else its state word.
    pub fn now_line(&self) -> String {
        match self.mark() {
            Mark::Running => self.activity.clone().unwrap_or_else(|| self.state_word().to_string()),
            _ => self.state_word().to_string(),
        }
    }

    /// How long it ran (still running: so far, at `now_ms`), as "42s", "3m" or "1h 5m". None while it is queued.
    pub fn time_label(&self, now_ms: i64) -> Option<String> {
        if self.mark() == Mark::Idle || (self.started_at <= 0 && self.duration_ms.is_none()) {
            return None;
        }
        let ms = self.duration_ms.map(|ms| ms as i64).unwrap_or_else(|| {
            self.ended_at
                .filter(|_| !self.running())
                .unwrap_or(now_ms)
                .saturating_sub(self.started_at)
        });
        Some(span_label(ms))
    }
}

/// A run's length as a row's time column says it: "42s", "3m" or "1h 5m". The sub-agent rows and the subsession
/// cards (`workspace/subsession_card.rs`) read it.
pub fn span_label(ms: i64) -> String {
    let secs = (ms / 1000).max(0);
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, secs / 60 % 60),
    }
}

/// The group card's head: "3 agents · 1 running · 1 needs you · 1 queued". Only the states some agent is in show;
/// when every agent is done it reads "3 agents · all done".
pub fn group_summary(rows: &[&AgentRow]) -> String {
    let count = |mark: Mark| {
        rows.iter()
            .filter(|row| row.policy.is_none() && row.mark() == mark)
            .count()
    };
    let blocked = rows.iter().filter(|row| row.policy.is_some()).count();
    let n = rows.len();
    let mut line = if n == 1 {
        "1 agent".to_string()
    } else {
        format!("{n} agents")
    };
    if n > 0 && count(Mark::Done) == n {
        line.push_str(" · all done");
        return line;
    }
    let parts = [
        (count(Mark::Running), "running"),
        (count(Mark::Needs), "needs you"),
        (count(Mark::Idle), "queued"),
        (count(Mark::Done), "done"),
        (count(Mark::Failed), "failed"),
        (count(Mark::Stopped), "stopped"),
        (blocked, "blocked"),
    ];
    for (n, word) in parts {
        if n > 0 {
            line.push_str(&format!(" · {n} {word}"));
        }
    }
    line
}

/// The rows the group card lists and how many wait behind "+N more".
pub fn group_split(total: usize) -> (usize, usize) {
    (total.min(GROUP_ROWS), total.saturating_sub(GROUP_ROWS))
}

/// The line after the last listed row.
pub fn more_line(more: usize) -> String {
    format!("+{more} more · Open Overview")
}

/// The end of a sub-agent's open body.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentEnd {
    pub call_id: String,
    pub running: bool,
    /// Nothing went under it yet: "Starting…" while it runs, else "No steps recorded."
    pub empty: bool,
    /// Its result, shown once it stopped running.
    pub outcome: Option<String>,
}

/// The policy boundary: a refusal is blocked, never a red failure.
pub fn policy_of(status: AgentStatus, reason: Option<&str>) -> Option<&str> {
    if status != AgentStatus::Failed {
        return None;
    }
    let reason = reason?;
    if !reason.get(..6)?.eq_ignore_ascii_case("policy") {
        return None;
    }
    let tail = &reason[6..];
    if tail
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some(tail.trim_start_matches(':').trim())
}
