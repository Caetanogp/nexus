//! Picking sessions for a bulk action (board S3), as plain functions: a click, a Shift-click range, the header box, and
//! what the bulk bar says the picked rows hold.

use std::collections::BTreeSet;

use crate::session_list::{Line, memory_words};

/// The picked sessions, and the row a Shift-click ranges from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub picked: BTreeSet<String>,
    pub anchor: Option<String>,
}

/// The header box: nothing, some or every shown row picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderBox {
    None,
    Mixed,
    All,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.picked.is_empty()
    }

    pub fn has(&self, id: &str) -> bool {
        self.picked.contains(id)
    }

    /// A click on a row's box: pick it, or drop it.
    pub fn toggle(&mut self, id: &str) {
        if !self.picked.remove(id) {
            self.picked.insert(id.to_string());
        }
        self.anchor = Some(id.to_string());
    }

    /// A Shift-click: pick every shown row from the anchor to `id`. Without an anchor in view, it picks `id` alone.
    pub fn range(&mut self, id: &str, shown: &[&str]) {
        let to = shown.iter().position(|shown| *shown == id);
        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| shown.iter().position(|shown| *shown == anchor));
        match (from, to) {
            (Some(from), Some(to)) => {
                let (low, high) = if from <= to { (from, to) } else { (to, from) };
                self.picked.extend(shown[low..=high].iter().map(|id| id.to_string()));
            }
            _ => self.toggle(id),
        }
    }

    /// The header box's state over the shown rows.
    pub fn header(&self, shown: &[&str]) -> HeaderBox {
        let picked = shown.iter().filter(|id| self.picked.contains(**id)).count();
        match picked {
            0 => HeaderBox::None,
            n if n == shown.len() => HeaderBox::All,
            _ => HeaderBox::Mixed,
        }
    }

    /// A click on the header box: pick every shown row, or, when all are picked, none.
    pub fn header_click(&mut self, shown: &[&str]) {
        if self.header(shown) == HeaderBox::All {
            for id in shown {
                self.picked.remove(*id);
            }
        } else {
            self.picked.extend(shown.iter().map(|id| id.to_string()));
        }
        self.anchor = None;
    }

    pub fn clear(&mut self) {
        self.picked.clear();
        self.anchor = None;
    }

    /// Forget sessions no longer shown (gone, or hidden by the filter or find), so the bar never counts or acts on a row
    /// the person cannot see.
    pub fn keep_only(&mut self, listed: &[&str]) {
        self.picked.retain(|id| listed.contains(&id.as_str()));
        if self.anchor.as_deref().is_some_and(|anchor| !listed.contains(&anchor)) {
            self.anchor = None;
        }
    }
}

/// What the bulk bar says (board S3): "4 selected" and "Stopping frees 2.7 GB of memory · their worktrees hold 9.6 GB".
pub fn bar_words(picked: &[&Line]) -> (String, String) {
    let memory: u64 = picked
        .iter()
        .filter(|line| line.state.live())
        .map(|line| u64::from(line.usage.rss_mb))
        .sum();
    let disk: u64 = picked.iter().filter_map(|line| line.worktree).sum();
    let mut note = Vec::new();
    if memory > 0 {
        note.push(format!("Stopping frees {} of memory", memory_words(memory)));
    }
    if disk > 0 {
        note.push(format!(
            "their worktrees hold {}",
            nexus_desktop_ui::format::disk_size(disk)
        ));
    }
    (format!("{} selected", picked.len()), note.join(" · "))
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
