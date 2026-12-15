//! What a "Free disk" confirmation does and says (boards D2 and D3), as plain functions. A plan is the list of steps
//! the dialog runs, the lines it shows and what it keeps. The safety rules stay `cleanup::can_go`'s: a plan only removes
//! a worktree the host still agrees can go, and the host checks again before it removes one.

use nexus_desktop_ui::format::disk_size;
use nexus_workbench::cleanup::Listed;

use crate::disk_rules::{SafeToFree, Suggestion, WorktreeRow};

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

    /// "Free 33.8 GB?"
    pub fn title(&self) -> String {
        format!("Free {}?", disk_size(self.bytes()))
    }

    /// The dialog's paragraph: what stays.
    pub fn promise(&self) -> &'static str {
        if self.steps.iter().any(|step| matches!(step, Step::Remove { .. })) {
            "Branches stay, so every session can be opened again. Its worktree is made again from the branch."
        } else {
            "Each worktree stays. The next build makes its output again."
        }
    }

    /// The primary button: "Free 33.8 GB", then "Freeing… 12.4 GB" while it runs.
    pub fn button(&self, freed: Option<u64>) -> String {
        match freed {
            Some(freed) => format!("Freeing… {}", disk_size(freed)),
            None => format!("Free {}", disk_size(self.bytes())),
        }
    }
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

fn worktrees(count: usize) -> String {
    if count == 1 {
        "1 worktree".into()
    } else {
        format!("{count} worktrees")
    }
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
        plan.lines.push(Line {
            kind: LineKind::Clear,
            text: format!("Clear build output in {}", worktrees(safe.idle_output.paths.len())),
            sub: Some("They rebuild on the next build."),
            bytes: safe.idle_output.bytes,
        });
        plan.steps.extend(clear_steps(rows, &safe.idle_output));
    }
    if wants(Which::Archived) && !safe.archived.is_empty() {
        plan.lines.push(Line {
            kind: LineKind::Archived,
            text: format!("Remove {} of archived sessions", worktrees(safe.archived.paths.len())),
            sub: None,
            bytes: safe.archived.bytes,
        });
        plan.steps.extend(remove_steps(rows, &safe.archived));
    }
    if wants(Which::Orphans) && !safe.orphans.is_empty() {
        plan.lines.push(Line {
            kind: LineKind::Orphans,
            text: format!("Remove {} with no session", worktrees(safe.orphans.paths.len())),
            sub: None,
            bytes: safe.orphans.bytes,
        });
        plan.steps.extend(remove_steps(rows, &safe.orphans));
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
