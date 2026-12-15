//! Rows that leave a list (board X1 and X2): a stopped command, a removed worktree, a session that no longer holds
//! anything. A list keeps each row that left for a moment and draws it where it was. It fades out over `UI_EXIT`, and
//! then its height folds over `COLLAPSE`. A row that leaves because the view changed (filter, sort, find, metric)
//! goes at once. So does every row under less motion.

use std::time::{Duration, Instant};

/// How long a row that left stays drawn: its fade, then its fold.
pub fn leave_time() -> Duration {
    nexus_desktop_ui::motion::UI_EXIT + nexus_desktop_ui::motion::COLLAPSE
}

/// A row that left: what it showed, where it was, and when it left.
#[derive(Clone, Debug, PartialEq)]
pub struct Gone<T> {
    pub key: String,
    pub item: T,
    pub at: usize,
    pub since: Instant,
}

/// One row to draw: still in the list, or leaving it.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry<T> {
    Here(T),
    Going(String, T),
}

/// One list's rows as last drawn, and those leaving.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaving<T> {
    view: String,
    shown: Vec<(String, T)>,
    gone: Vec<Gone<T>>,
}

impl<T> Default for Leaving<T> {
    fn default() -> Self {
        Self {
            view: String::new(),
            shown: Vec::new(),
            gone: Vec::new(),
        }
    }
}

impl<T: Clone> Leaving<T> {
    /// The list as drawn now, keyed. `view` names what it shows; `animate` is false under less motion. True when a row
    /// just left: draw again once it has gone.
    pub fn update(&mut self, view: &str, now: Vec<(String, T)>, at: Instant, animate: bool) -> bool {
        let keep = leave_time();
        self.gone.retain(|gone| {
            at.saturating_duration_since(gone.since) < keep && !now.iter().any(|(key, _)| *key == gone.key)
        });
        let mut left = false;
        if !animate || view != self.view {
            self.gone.clear();
        } else {
            for (at_ix, (key, item)) in self.shown.iter().enumerate() {
                let still = now.iter().any(|(each, _)| each == key);
                let going = self.gone.iter().any(|gone| gone.key == *key);
                if !still && !going {
                    self.gone.push(Gone {
                        key: key.clone(),
                        item: item.clone(),
                        at: at_ix,
                        since: at,
                    });
                    left = true;
                }
            }
        }
        self.view = view.to_string();
        self.shown = now;
        left
    }

    /// The rows to draw: the list, with each leaving row back where it was.
    pub fn entries(&self) -> Vec<Entry<T>> {
        let mut entries: Vec<Entry<T>> = self.shown.iter().map(|(_, item)| Entry::Here(item.clone())).collect();
        let mut gone: Vec<&Gone<T>> = self.gone.iter().collect();
        gone.sort_by_key(|gone| gone.at);
        for gone in gone {
            let at = gone.at.min(entries.len());
            entries.insert(at, Entry::Going(gone.key.clone(), gone.item.clone()));
        }
        entries
    }
}

/// A leaving row's opacity and the share of its height still drawn, `t` of the way through [`leave_time`].
pub fn leave_shape(t: f32) -> (f32, f32) {
    let motion = nexus_desktop_ui::motion::UI_EXIT.as_secs_f32();
    let total = leave_time().as_secs_f32();
    let fade = motion / total;
    let opacity = (1. - t / fade).clamp(0., 1.);
    let fold = ((t - fade) / (1. - fade)).clamp(0., 1.);
    (opacity, 1. - nexus_desktop_ui::motion::ease_out(fold))
}

#[cfg(test)]
#[path = "leaving_tests.rs"]
mod tests;
