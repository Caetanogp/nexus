//! The window's Back and Forward list: the places visited, where in the list the window is, and the tickets that
//! guard a restore in flight. `Workspace` holds one and changes the list only through these methods.
use super::super::Place;
use super::super::runs::Source;
use super::ScrollRestore;
use std::collections::HashMap;

pub(in crate::workspace) struct Journal {
    /// Every place visited, oldest first. Never empty while the journal is live.
    pub(in crate::workspace) places: Vec<Place>,
    /// The entry on screen.
    pub(in crate::workspace) at: usize,
    /// Moves on with each new route or restore, so an older deferred restore sees that it is stale.
    pub(in crate::workspace) epoch: u64,
    /// Parked with a retained window (`retain`): no visit is recorded until `restore`.
    pub(in crate::workspace) retired: bool,
    /// A step back or forward is opening its entry: the opening is not a new visit.
    pub(in crate::workspace) restoring: bool,
    /// The person (or a tray or deep link) chose a place in this window.
    pub(in crate::workspace) explicit: bool,
    /// Where a Code or pull request entry's session came from, so a step back reopens it only from there.
    pub(in crate::workspace) sources: HashMap<usize, Source>,
    /// The Settings scroll position a step back is still bringing back.
    pub(in crate::workspace) scroll: Option<ScrollRestore>,
    /// Tests read the places saved for the next launch here instead of on disk.
    #[cfg(test)]
    pub(in crate::workspace) place_sink: Option<std::rc::Rc<std::cell::RefCell<Vec<crate::paths::LastPlace>>>>,
}

impl Default for Journal {
    fn default() -> Self {
        Self {
            places: vec![Place::Chat(None)],
            at: 0,
            epoch: 0,
            retired: false,
            restoring: false,
            explicit: false,
            sources: HashMap::new(),
            scroll: None,
            #[cfg(test)]
            place_sink: None,
        }
    }
}

impl Journal {
    /// The entry on screen.
    pub(in crate::workspace) fn current(&self) -> Option<&Place> {
        self.places.get(self.at)
    }

    pub(in crate::workspace) fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub(in crate::workspace) fn can_go_forward(&self) -> bool {
        self.at + 1 < self.places.len()
    }

    /// Ends any restore in flight: its deferred frame sees a newer epoch and does nothing.
    pub(in crate::workspace) fn cancel_restore(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.scroll = None;
    }

    /// Notes `source` for the entry on screen, when `place` is that entry. Answers whether it was.
    pub(in crate::workspace) fn revisit(&mut self, place: &Place, source: Option<Source>) -> bool {
        if self.current() != Some(place) {
            return false;
        }
        if let Some(source) = source {
            self.sources.insert(self.at, source);
        }
        true
    }

    /// Adds `place` after the entry on screen and moves to it. The entries ahead of it are dropped, as in a browser.
    pub(in crate::workspace) fn push(&mut self, place: Place, source: Option<Source>) {
        self.places.truncate(self.at + 1);
        let at = self.at;
        self.sources.retain(|entry, _| *entry <= at);
        self.places.push(place);
        self.at = self.places.len() - 1;
        if let Some(source) = source {
            self.sources.insert(self.at, source);
        }
    }

    /// Back to one entry, the empty chat.
    pub(in crate::workspace) fn clear(&mut self) {
        self.cancel_restore();
        self.places = vec![Place::Chat(None)];
        self.at = 0;
        self.explicit = false;
        self.sources.clear();
    }

    /// One entry, `place`, on screen: the list a fresh window in another mode starts with.
    pub(in crate::workspace) fn start_at(&mut self, place: Place) {
        self.clear();
        self.places = vec![place];
    }

    /// Takes the list out for a retained window and stops recording visits: (places, entry on screen, sources).
    pub(in crate::workspace) fn retire(&mut self) -> (Vec<Place>, usize, HashMap<usize, Source>) {
        self.cancel_restore();
        self.retired = true;
        let at = std::mem::take(&mut self.at);
        (std::mem::take(&mut self.places), at, std::mem::take(&mut self.sources))
    }

    /// Puts back a list `retire` took out, and records visits again. An empty list becomes the empty chat.
    pub(in crate::workspace) fn restore(&mut self, places: Vec<Place>, at: usize, sources: HashMap<usize, Source>) {
        self.cancel_restore();
        self.retired = false;
        self.places = if places.is_empty() {
            vec![Place::Chat(None)]
        } else {
            places
        };
        self.at = at.min(self.places.len() - 1);
        self.sources = sources;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(n: u8) -> Source {
        Source::Machine(format!("m{n}"))
    }

    #[test]
    fn a_visit_drops_the_entries_ahead_and_their_sources() {
        let mut journal = Journal::default();
        journal.push(Place::Library, None);
        journal.push(Place::Code("a".into()), Some(source(1)));
        journal.push(Place::Inbox, None);
        journal.at = 1;
        journal.push(Place::Code("b".into()), Some(source(2)));
        assert_eq!(
            journal.places,
            [Place::Chat(None), Place::Library, Place::Code("b".into())]
        );
        assert_eq!(journal.at, 2);
        assert_eq!(journal.sources, HashMap::from([(2, source(2))]));
        assert!(journal.can_go_back() && !journal.can_go_forward());
    }

    #[test]
    fn the_same_place_again_only_updates_its_source() {
        let mut journal = Journal::default();
        journal.push(Place::Code("a".into()), None);
        assert!(journal.revisit(&Place::Code("a".into()), Some(source(1))));
        assert!(!journal.revisit(&Place::Library, None));
        assert_eq!(journal.places.len(), 2);
        assert_eq!(journal.sources.get(&1), Some(&source(1)));
    }

    #[test]
    fn retire_and_restore_keep_the_list_and_clamp_the_entry() {
        let mut journal = Journal::default();
        journal.push(Place::Library, None);
        let epoch = journal.epoch;
        let (places, at, sources) = journal.retire();
        assert!(journal.retired && journal.places.is_empty() && journal.at == 0);
        assert_ne!(journal.epoch, epoch, "a restore in flight is cancelled");
        journal.restore(places, at + 5, sources);
        assert!(!journal.retired);
        assert_eq!(journal.current(), Some(&Place::Library));
        journal.restore(Vec::new(), 3, HashMap::new());
        assert_eq!(journal.places, [Place::Chat(None)]);
        assert_eq!(journal.at, 0);
    }
}
