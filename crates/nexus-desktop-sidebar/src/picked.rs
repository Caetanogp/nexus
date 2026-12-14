//! The sidebar's select mode state: the Code sessions picked at once, where a Shift-click's range starts, and the bulk
//! bar's open menu. The app's `workspace/sidebar_select.rs` draws the mode and runs its actions.

use std::collections::HashSet;

/// Which of the bar's menus is open: the Snooze presets, More, or More's Delete confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkMenu {
    Snooze,
    More,
    Delete,
}

/// The picked sessions, where the next Shift-click's range starts, and whether the sidebar is in select mode.
#[derive(Default)]
pub struct Picked {
    pub ids: HashSet<String>,
    pub anchor: Option<String>,
    /// Select mode: checks on every row, a click picks. On from Select, Ctrl-click or Shift-click until Done or Esc.
    pub mode: bool,
    /// The bar's open menu.
    pub menu: Option<BulkMenu>,
}

impl Picked {
    pub fn has(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    /// Ends select mode and lets go of every picked row: Done, Esc, an action, or a drag that carried them
    /// (`session_drag.rs`).
    pub fn clear(&mut self) {
        self.ids.clear();
        self.menu = None;
        self.mode = false;
    }

    /// Select mode with only `id` picked: a session menu's Select.
    pub fn start(&mut self, id: &str) {
        self.ids = HashSet::from([id.to_string()]);
        self.anchor = Some(id.to_string());
        self.menu = None;
        self.mode = true;
    }

    pub fn toggle(&mut self, id: &str) {
        if !self.ids.remove(id) {
            self.ids.insert(id.to_string());
        }
        self.anchor = Some(id.to_string());
        self.menu = None;
        self.mode = true;
    }

    /// Every row of `order` from the anchor (or `fallback`, the open session) to `id`, both ends in, whichever way
    /// round. With neither drawn, only `id`. The anchor stays, so the range can be redrawn.
    pub fn range(&mut self, id: &str, order: &[String], fallback: Option<&str>) {
        let drawn = |candidate: &str| order.iter().position(|row| row == candidate);
        let from = self
            .anchor
            .as_deref()
            .and_then(drawn)
            .or_else(|| fallback.and_then(drawn));
        match (from, drawn(id)) {
            (Some(from), Some(to)) => {
                self.ids = order[from.min(to)..=from.max(to)].iter().cloned().collect();
                self.anchor = Some(order[from].clone());
            }
            _ => {
                self.ids = HashSet::from([id.to_string()]);
                self.anchor = Some(id.to_string());
            }
        }
        self.menu = None;
        self.mode = true;
    }

    /// Picks every row of `shown`, keeping the picks the list does not show (Ctrl+A).
    pub fn add_all(&mut self, shown: &[String]) {
        self.ids.extend(shown.iter().cloned());
        self.menu = None;
        self.mode = true;
    }

    /// The head's check: picks every row shown, or lets go of them when all of them are picked already. Picks the
    /// list does not show are left as they are.
    pub fn flip_all(&mut self, shown: &[String]) {
        if shown.iter().all(|id| self.ids.contains(id)) {
            for id in shown {
                self.ids.remove(id);
            }
        } else {
            self.ids.extend(shown.iter().cloned());
        }
        self.menu = None;
        self.mode = true;
    }
}

/// How many of the rows shown are picked, as the head's check draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Empty,
    Some,
    All,
}

/// The head's check for `shown`, the rows the list draws now. No rows shown draws it empty.
pub fn check_of(picked: &Picked, shown: &[String]) -> Check {
    let on = shown.iter().filter(|id| picked.has(id)).count();
    if on == 0 {
        Check::Empty
    } else if on == shown.len() {
        Check::All
    } else {
        Check::Some
    }
}

/// The picks the list does not show, among the sessions that still exist.
pub fn hidden(picked: &Picked, shown: &[String], exists: impl Fn(&str) -> bool) -> usize {
    picked.ids.iter().filter(|id| exists(id) && !shown.contains(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Vec<String> {
        ["a", "b", "c", "d", "e"].map(String::from).to_vec()
    }

    fn sorted(picked: &Picked) -> Vec<&str> {
        let mut ids: Vec<&str> = picked.ids.iter().map(String::as_str).collect();
        ids.sort();
        ids
    }

    #[test]
    fn toggles_one_row_in_and_out() {
        let mut picked = Picked::default();
        picked.toggle("b");
        picked.toggle("d");
        assert_eq!(sorted(&picked), ["b", "d"]);
        picked.toggle("b");
        assert_eq!(sorted(&picked), ["d"]);
    }

    #[test]
    fn ranges_either_way_round_and_redraws_from_the_anchor() {
        let mut picked = Picked::default();
        picked.toggle("b");
        picked.range("d", &order(), None);
        assert_eq!(sorted(&picked), ["b", "c", "d"]);
        picked.range("a", &order(), None);
        assert_eq!(sorted(&picked), ["a", "b"]);
    }

    #[test]
    fn range_without_an_anchor_starts_at_the_open_session_else_picks_one() {
        let mut picked = Picked::default();
        picked.range("c", &order(), Some("a"));
        assert_eq!(sorted(&picked), ["a", "b", "c"]);
        let mut picked = Picked::default();
        picked.range("c", &order(), None);
        assert_eq!(sorted(&picked), ["c"]);
        let mut picked = Picked {
            anchor: Some("gone".into()),
            ..Picked::default()
        };
        picked.range("b", &order(), Some("d"));
        assert_eq!(sorted(&picked), ["b", "c", "d"]);
    }

    #[test]
    fn select_starts_the_mode_with_one_row_and_clear_ends_it() {
        let mut picked = Picked::default();
        picked.toggle("a");
        picked.start("c");
        assert!(picked.mode);
        assert_eq!(sorted(&picked), ["c"]);
        // Letting go of the last row keeps the mode: the person is still choosing.
        picked.toggle("c");
        assert!(picked.mode);
        assert!(sorted(&picked).is_empty());
        picked.clear();
        assert!(!picked.mode);
    }

    #[test]
    fn the_head_check_flips_only_the_rows_shown() {
        let shown = ["a", "b", "c"].map(String::from).to_vec();
        let mut picked = Picked::default();
        picked.start("z");
        assert_eq!(check_of(&picked, &shown), Check::Empty);
        picked.toggle("b");
        assert_eq!(check_of(&picked, &shown), Check::Some);
        picked.flip_all(&shown);
        assert_eq!(check_of(&picked, &shown), Check::All);
        // A pick the filter hides stays through both flips.
        assert_eq!(sorted(&picked), ["a", "b", "c", "z"]);
        picked.flip_all(&shown);
        assert_eq!(sorted(&picked), ["z"]);
        assert_eq!(check_of(&picked, &[]), Check::Empty);
    }

    #[test]
    fn counts_the_existing_picks_the_list_does_not_show() {
        let shown = ["a", "b"].map(String::from).to_vec();
        let mut picked = Picked::default();
        picked.add_all(&shown);
        picked.toggle("c");
        picked.toggle("gone");
        assert_eq!(hidden(&picked, &shown, |id| id != "gone"), 1);
    }
}
