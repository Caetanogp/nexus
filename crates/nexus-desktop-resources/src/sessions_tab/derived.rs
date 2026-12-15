//! The Sessions tab's derived state: the lines, figures, filter counts, order and leaving rows. The page computes it
//! when an input changes (the session list, a sample, the holds, a disk scan event, the filter, sort or find), and
//! `render` only reads it. A working dot redraws the page about 30 times a second, so `render` must not scan, sort
//! or clone the list.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::{AppContext as _, Context, Entity};

use super::pulse::PulseDot;
use crate::leaving::Entry;
use crate::page::ResourcesPage;
use crate::session_list::{self, Figures, Line, Measuring, Sort, State};

/// What `render` reads.
#[derive(Default)]
pub struct Derived {
    pub measuring: Measuring,
    /// How many sessions the tab lists (the tab row's count).
    pub count: usize,
    /// Every listed session with its numbers, before the filter and find.
    pub lines: Vec<Rc<Line>>,
    pub figures: Figures,
    /// How many lines each filter keeps.
    pub counts: [usize; 4],
    /// The sort in use: none until the first sample.
    pub sort: Option<Sort>,
    /// The shown rows, with each leaving row where it was.
    pub entries: Vec<Entry<Rc<Line>>>,
    /// Sessions with a worktree that "Free disk" can remove. The plan itself is built on click.
    pub freeable: HashSet<String>,
    /// Each working row's breathing dot, by session id.
    pub dots: HashMap<String, Entity<PulseDot>>,
    /// Which disk rows it read: their buffer's address and length.
    pub disk_seen: (usize, usize),
    /// How many times it was computed: a test reads it.
    pub computed: usize,
}

/// The disk rows' identity: a new list is a new buffer. The disk scan notifies when its rows change, but a caller
/// that sets them directly does not.
fn disk_key(rows: &[crate::disk_rules::WorktreeRow]) -> (usize, usize) {
    (rows.as_ptr() as usize, rows.len())
}

impl ResourcesPage {
    /// Compute the derived state again if the disk rows changed without a notify. A cheap check, so `render` may run
    /// it; it does nothing on the frames a working dot asks for.
    pub(crate) fn recompute_if_disk_moved(&mut self, cx: &mut Context<Self>) {
        if disk_key(self.disk.read(cx).rows()) != self.sessions_ui.derived.disk_seen {
            self.recompute_sessions(cx);
        }
    }

    /// Compute the Sessions tab's derived state again. Call it when an input changes, never from `render`.
    pub(crate) fn recompute_sessions(&mut self, cx: &mut Context<Self>) {
        let sampled = self
            .sampling
            .read(cx)
            .latest()
            .map(|latest| latest.sessions.clone())
            .unwrap_or_default();
        let seen = crate::session_rules::Seen {
            sampled: &sampled,
            holds: &self.holds,
        };
        self.sessions = crate::session_rules::running(&self.listed_sessions, seen);
        let measuring = self.measuring(cx);
        let (lines, figures) = self.session_lines(cx);
        let lines: Vec<Rc<Line>> = lines.into_iter().map(Rc::new).collect();
        let counts = session_list::counts_of(lines.iter().map(|line| line.state));
        let ui = &self.sessions_ui;
        let sort = session_list::sort_in_use(ui.sort, measuring);
        let shown = session_list::shown(lines.clone(), ui.filter, &ui.find_text, sort);
        let freeable = lines
            .iter()
            .filter(|line| {
                let stop: Vec<String> = line.state.live().then(|| line.row.id.clone()).into_iter().collect();
                line.row.branch.is_some() && !self.free_plan_for(&[line.row.id.as_str()], &stop, cx).is_empty()
            })
            .map(|line| line.row.id.clone())
            .collect();
        // A row that leaves while the view stays (it stopped holding anything, it was archived) fades and folds. A
        // new filter, find or sort redraws the list at once, as does the switch to the picked sort once numbers exist.
        let ui = &mut self.sessions_ui;
        ui.shown = shown.iter().map(|line| line.row.id.clone()).collect();
        // Prune against the shown rows, not every listed one: a row the filter or find hides drops out of the pick,
        // so the bar's count and its Stop and Archive cover only rows the person sees.
        let visible: Vec<&str> = ui.shown.iter().map(String::as_str).collect();
        ui.selection.keep_only(&visible);
        let view = format!("{:?}|{:?}|{}", ui.filter, sort, ui.find_text);
        let keyed = shown.into_iter().map(|line| (line.row.id.clone(), line)).collect();
        let now = cx.background_executor().now();
        if ui.leaving.update(&view, keyed, now, !cx.reduce_motion()) {
            // Once the row has gone, drop it from the entries.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(crate::leaving::leave_time()).await;
                this.update(cx, |this, cx| {
                    this.recompute_sessions(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        let entries = self.sessions_ui.leaving.entries();
        let working: HashSet<&str> = lines
            .iter()
            .filter(|line| line.state == State::Working)
            .map(|line| line.row.id.as_str())
            .collect();
        let mut dots = std::mem::take(&mut self.sessions_ui.derived.dots);
        dots.retain(|id, _| working.contains(id.as_str()));
        for id in working {
            dots.entry(id.to_string()).or_insert_with(|| cx.new(|_| PulseDot));
        }
        let computed = self.sessions_ui.derived.computed + 1;
        let disk_seen = disk_key(self.disk.read(cx).rows());
        self.sessions_ui.derived = Derived {
            disk_seen,
            measuring,
            count: lines.len(),
            lines,
            figures,
            counts,
            sort,
            entries,
            freeable,
            dots,
            computed,
        };
    }
}
