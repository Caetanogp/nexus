//! What a "Free disk" confirmation does and says (boards D2 and D3), as plain functions. A plan is the list of steps
//! the dialog runs, the lines it shows and what it keeps. The safety rules stay `cleanup::can_go`'s: a plan only removes
//! a worktree the host still agrees can go, and the host checks again before it removes one.
//!
//! While it runs (design page "Resources: Free disk progress", boards F1–F4), each step has a [`StepState`] and each
//! line reads its own [`LineProgress`] from the states of the steps it covers.

use std::ops::Range;

use nexus_desktop_ui::format::disk_size;
use nexus_workbench::cleanup::Listed;

use crate::disk_rules::{SafeToFree, Suggestion, WorktreeRow, worktrees};

/// One thing the dialog does.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Remove a worktree's build output; the worktree stays.
    Clear { path: String, bytes: u64 },
    /// Remove a worktree and keep its branch. `stop` names the session to stop first.
    Remove {
        listed: Listed,
        bytes: u64,
        stop: Option<String>,
    },
}

impl Step {
    pub fn bytes(&self) -> u64 {
        match self {
            Step::Clear { bytes, .. } | Step::Remove { bytes, .. } => *bytes,
        }
    }

    pub fn path(&self) -> &str {
        match self {
            Step::Clear { path, .. } => path,
            Step::Remove { listed, .. } => &listed.path,
        }
    }
}

/// A line of the dialog's list: what goes, and how much.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Clear,
    Archived,
    Orphans,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: LineKind,
    pub text: String,
    pub sub: Option<&'static str>,
    pub bytes: u64,
    /// The plan's steps this line covers.
    pub steps: Range<usize>,
}

/// Where one step is while the dialog runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running,
    /// Waiting for a stopped session to let go of its worktree.
    Waiting,
    /// Done: the bytes it freed.
    Done(u64),
    /// The host refused it, such as a worktree that gained changes meanwhile.
    Skipped,
}

impl StepState {
    fn finished(self) -> bool {
        matches!(self, StepState::Done(_) | StepState::Skipped)
    }
}

/// What a line shows while the dialog runs (boards F1–F4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineProgress {
    /// Not reached yet: the line as it was asked.
    Pending,
    /// One of its steps runs: a turning arc, and which step.
    Working(String),
    /// Every step ended and at least one freed something: a check.
    Done { sub: String, bytes: u64 },
    /// Every step was skipped.
    Skipped(String),
}

/// The dialog's content and its steps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub lines: Vec<Line>,
    /// "Kept: 3 with uncommitted changes, …".
    pub kept: Option<String>,
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn bytes(&self) -> u64 {
        self.steps.iter().map(Step::bytes).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// A line and the steps it covers.
    fn add(&mut self, kind: LineKind, text: String, sub: Option<&'static str>, bytes: u64, steps: Vec<Step>) {
        let start = self.steps.len();
        self.steps.extend(steps);
        self.lines.push(Line {
            kind,
            text,
            sub,
            bytes,
            steps: start..self.steps.len(),
        });
    }

    /// "Free 33.8 GB?" while it asks, "Freeing 33.8 GB" while it runs, "Freed 31.2 GB" once it ends.
    pub fn title(&self, freed: Option<u64>, done: bool) -> String {
        match freed {
            None => format!("Free {}?", disk_size(self.bytes())),
            Some(freed) if done => format!("Freed {}", disk_size(freed)),
            Some(_) => format!("Freeing {}", disk_size(self.bytes())),
        }
    }

    /// The progress bar's words: "12.4 GB of 33.8 GB", then "Done".
    pub fn progress_label(&self, freed: u64, done: bool) -> String {
        if done {
            "Done".to_string()
        } else {
            format!("{} of {}", disk_size(freed), disk_size(self.bytes()))
        }
    }

    /// How much of the bar is filled, 0 to 1.
    pub fn share(&self, freed: u64, done: bool) -> f32 {
        let total = self.bytes();
        if done {
            1.
        } else if total == 0 {
            0.
        } else {
            (freed as f64 / total as f64).clamp(0., 1.) as f32
        }
    }

    /// What `line` shows, given each step's state.
    pub fn line_progress(&self, line: &Line, states: &[StepState]) -> LineProgress {
        let range = line.steps.start.min(states.len())..line.steps.end.min(states.len());
        let mine = &states[range.clone()];
        let count = mine.len();
        let removes = line.kind != LineKind::Clear;
        let (verb, verbing) = if removes {
            ("removed", "Removing")
        } else {
            ("cleared", "Clearing")
        };
        if mine.contains(&StepState::Waiting) {
            return LineProgress::Working("Waiting for the session to stop…".to_string());
        }
        if let Some(at) = mine.iter().position(|state| *state == StepState::Running) {
            let name = worktree_name(self.steps[range.start + at].path());
            let ended = mine.iter().filter(|state| state.finished()).count();
            return LineProgress::Working(if count == 1 {
                format!("{verbing} {name}")
            } else {
                format!("{ended} of {count} {verb} · {name}")
            });
        }
        if count == 0 || !mine.iter().all(|state| state.finished()) {
            return LineProgress::Pending;
        }
        let done = mine.iter().filter(|state| matches!(state, StepState::Done(_))).count();
        let skipped = count - done;
        let bytes = mine
            .iter()
            .map(|state| match state {
                StepState::Done(bytes) => *bytes,
                _ => 0,
            })
            .sum();
        if done == 0 {
            return LineProgress::Skipped("Skipped: it changed meanwhile".to_string());
        }
        let sub = match (count, skipped) {
            (1, _) => capitalized(verb),
            (_, 0) => format!("{done} {verb}"),
            _ => format!("{done} {verb} · {skipped} skipped"),
        };
        LineProgress::Done { sub, bytes }
    }

    /// The dialog's paragraph: what stays.
    pub fn promise(&self) -> &'static str {
        if self.steps.iter().any(|step| matches!(step, Step::Remove { .. })) {
            "Branches stay, so every session can be opened again. Its worktree is made again from the branch."
        } else {
            "Each worktree stays. The next build makes its output again."
        }
    }

    /// The primary button before it runs: "Free 33.8 GB". While it runs, the button is the progress bar.
    pub fn button(&self) -> String {
        format!("Free {}", disk_size(self.bytes()))
    }
}

/// A worktree's folder name, the last part of its path.
fn worktree_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// Which of the three "Safe to free now" suggestions a plan runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    IdleOutput,
    Archived,
    Orphans,
}

fn row<'a>(rows: &'a [WorktreeRow], path: &str) -> Option<&'a WorktreeRow> {
    rows.iter().find(|row| row.listed.path == path)
}

fn clear_steps(rows: &[WorktreeRow], suggestion: &Suggestion) -> Vec<Step> {
    suggestion
        .paths
        .iter()
        .filter_map(|path| {
            let size = row(rows, path)?.size.as_ref()?;
            Some(Step::Clear {
                path: path.clone(),
                bytes: size.output_total(),
            })
        })
        .collect()
}

fn remove_steps(rows: &[WorktreeRow], suggestion: &Suggestion) -> Vec<Step> {
    suggestion
        .paths
        .iter()
        .filter_map(|path| {
            let row = row(rows, path)?;
            Some(Step::Remove {
                listed: row.listed.clone(),
                bytes: row.size.as_ref()?.total(),
                stop: None,
            })
        })
        .collect()
}

/// The plan for the suggestions: all three with `None` ("Free 33.8 GB…"), else one.
pub fn suggestions(rows: &[WorktreeRow], safe: &SafeToFree, which: Option<Which>) -> Plan {
    let wants = |each: Which| which.is_none_or(|which| which == each);
    let mut plan = Plan::default();
    if wants(Which::IdleOutput) && !safe.idle_output.is_empty() {
        plan.add(
            LineKind::Clear,
            format!("Clear build output in {}", worktrees(safe.idle_output.paths.len())),
            Some("They rebuild on the next build."),
            safe.idle_output.bytes,
            clear_steps(rows, &safe.idle_output),
        );
    }
    if wants(Which::Archived) && !safe.archived.is_empty() {
        plan.add(
            LineKind::Archived,
            format!("Remove {} of archived sessions", worktrees(safe.archived.paths.len())),
            None,
            safe.archived.bytes,
            remove_steps(rows, &safe.archived),
        );
    }
    if wants(Which::Orphans) && !safe.orphans.is_empty() {
        plan.add(
            LineKind::Orphans,
            format!("Remove {} with no session", worktrees(safe.orphans.paths.len())),
            None,
            safe.orphans.bytes,
            remove_steps(rows, &safe.orphans),
        );
    }
    if which != Some(Which::IdleOutput) {
        plan.kept = safe.kept.line();
    }
    plan
}

/// "Free disk…" on worktrees: remove each that can go. `stop` lists sessions to stop first ("Stop and free disk…"),
/// whose worktrees are in use until they stop. A worktree that would lose work stays, and the plan says so.
pub fn remove(picked: &[&WorktreeRow], stop: &[String]) -> Plan {
    let mut plan = Plan::default();
    let mut kept = 0;
    for row in picked {
        let Some(size) = &row.size else { continue };
        let stopping = row.listed.thread_id.as_ref().filter(|id| stop.contains(id)).cloned();
        let in_use_only = row.can_go == Some(nexus_workbench::cleanup::CanGo::InUse);
        if !(row.removable() || (stopping.is_some() && in_use_only)) {
            kept += 1;
            continue;
        }
        plan.steps.push(Step::Remove {
            listed: row.listed.clone(),
            bytes: size.total(),
            stop: stopping,
        });
    }
    if !plan.steps.is_empty() {
        let count = plan.steps.len();
        let stops = plan
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Remove { stop: Some(_), .. }))
            .count();
        let text = match stops {
            0 => format!("Remove {}", worktrees(count)),
            1 if count == 1 => "Stop the session and remove its worktree".to_string(),
            _ => format!("Stop {stops} and remove {}", worktrees(count)),
        };
        plan.lines.push(Line {
            kind: LineKind::Remove,
            text,
            sub: Some("The branch stays."),
            bytes: plan.bytes(),
            steps: 0..count,
        });
    }
    if kept > 0 {
        plan.kept = Some(format!("Kept: {kept} that would lose work"));
    }
    plan
}

/// Board D3's line where the suggestions were: no toast.
pub fn after_line(freed: u64, skipped: usize, left: &SafeToFree) -> String {
    let mut line = format!("Freed {} just now.", disk_size(freed));
    if skipped > 0 {
        line.push_str(&format!(" Skipped {} that changed meanwhile.", worktrees(skipped)));
    }
    if left.is_empty() {
        line.push_str(" Nothing else is safe to free.");
    } else {
        line.push_str(&format!(" {} more is safe to free.", disk_size(left.bytes())));
    }
    line
}

#[cfg(test)]
#[path = "free_plan_tests.rs"]
mod tests;
