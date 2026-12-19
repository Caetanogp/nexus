//! A slash query can outlive its project, thread or harness process.
//!
//! The composer's inventory comes from several sources ([`Source`]), and each one lands on its own: a slow probe never
//! holds back a fast read. A read can start an agent process on the execution host, so one answer per source serves
//! every "/" typed in the same context for [`FRESH`]. Typing "/" again after that shows the kept answer at once and
//! reads again behind it. A failed read waits out the same time, so a broken harness never starts a process per
//! keystroke, and the menu says it failed until the next read.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::Task;
use nexus_workbench::code_skills::{Inventory, Source, Target};
use nexus_workbench::event::{SessionAgent, Via};

/// How long an answer, or a failed read, stands before the next "/" reads again.
pub const FRESH: Duration = Duration::from_secs(60);

/// The sources a context reads, in the order the menu lists them.
pub const SOURCES: [Source; 2] = [Source::Harness, Source::Mcp];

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

/// One source's reads for the current context.
#[derive(Default)]
struct Read {
    answer: Option<Inventory>,
    /// When the last read started.
    started: Option<Instant>,
    serial: u64,
    pending: bool,
    /// The last read failed: the kept answer, if any, is older than it.
    failed: bool,
    task: Option<Task<()>>,
}

impl Read {
    fn needs_read(&self, now: Instant) -> bool {
        !self.pending
            && self
                .started
                .is_none_or(|started| now.saturating_duration_since(started) >= FRESH)
    }
}

/// What the menu says about the sources still out, or the ones that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    Loading,
    Failed,
}

#[derive(Default)]
pub struct Discovery {
    context: Option<Context>,
    reads: [Read; SOURCES.len()],
    serial: u64,
}

fn slot(source: Source) -> usize {
    match source {
        Source::Harness => 0,
        Source::Mcp => 1,
    }
}

impl Discovery {
    pub fn needs_read(&self, context: &Context, source: Source) -> bool {
        self.needs_read_at(context, source, Instant::now())
    }

    fn needs_read_at(&self, context: &Context, source: Source, now: Instant) -> bool {
        self.context.as_ref() != Some(context) || self.reads[slot(source)].needs_read(now)
    }

    pub fn begin(&mut self, context: Context, source: Source) -> u64 {
        self.begin_at(context, source, Instant::now())
    }

    fn begin_at(&mut self, context: Context, source: Source, now: Instant) -> u64 {
        // Another context drops every source's answer and its running read. The same context keeps showing each
        // source's last answer while its new read runs.
        if self.context.as_ref() != Some(&context) {
            self.reads = Default::default();
            self.context = Some(context);
        }
        self.serial = self.serial.wrapping_add(1);
        let read = &mut self.reads[slot(source)];
        read.pending = true;
        read.started = Some(now);
        read.serial = self.serial;
        self.serial
    }

    /// Keep `source`'s running read alive until it lands.
    pub fn hold(&mut self, source: Source, task: Task<()>) {
        self.reads[slot(source)].task = Some(task);
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    /// A read landed. A failed one (`Err`) keeps the source's last answer and marks it failed. An answer for a
    /// replaced context, or a replaced read, changes nothing.
    pub fn finish(&mut self, serial: u64, source: Source, current: Option<&Context>, answer: Result<Inventory, ()>) {
        let same_context = self.context.as_ref() == current;
        let read = &mut self.reads[slot(source)];
        if read.serial != serial || !read.pending {
            return;
        }
        read.pending = false;
        read.task = None;
        if !same_context {
            return;
        }
        match answer {
            Ok(answer) => {
                read.answer = Some(answer);
                read.failed = false;
            }
            Err(()) => read.failed = true,
        }
    }

    pub fn inventory(&self, current: Option<&Context>, source: Source) -> Option<&Inventory> {
        (self.context.as_ref() == current)
            .then(|| self.reads[slot(source)].answer.as_ref())
            .flatten()
    }

    /// The sources of `current` still loading, or whose last read failed, in [`SOURCES`] order.
    pub fn states(&self, current: Option<&Context>) -> Vec<(Source, SourceState)> {
        if current.is_none() || self.context.as_ref() != current {
            return Vec::new();
        }
        SOURCES
            .into_iter()
            .filter_map(|source| {
                let read = &self.reads[slot(source)];
                if read.pending {
                    Some((source, SourceState::Loading))
                } else {
                    read.failed.then_some((source, SourceState::Failed))
                }
            })
            .collect()
    }

    /// `source` is loading for `current` and has no answer kept from an earlier read: the menu holds its place.
    pub fn first_read(&self, current: Option<&Context>, source: Source) -> bool {
        let read = &self.reads[slot(source)];
        self.context.as_ref() == current && read.pending && read.answer.is_none()
    }

    /// When `source`'s running read started, for the menu's delay before it says a refresh runs.
    pub fn started(&self, current: Option<&Context>, source: Source) -> Option<Instant> {
        let read = &self.reads[slot(source)];
        (self.context.as_ref() == current && read.pending)
            .then_some(read.started)
            .flatten()
    }
}

#[cfg(test)]
#[path = "discovery_tests.rs"]
mod tests;
