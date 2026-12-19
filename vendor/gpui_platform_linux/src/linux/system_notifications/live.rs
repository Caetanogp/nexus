//! Nexus: Track the notification ids the server can still act on.

use std::collections::{HashMap, VecDeque};

use gpui::SharedString;

pub(super) const DEFAULT_ACTION: &str = "default";

/// Bounds local state when the server keeps expired popups in its history.
const MAX_LIVE: usize = 256;

pub(super) struct Entry {
    pub(super) tag: SharedString,
    pub(super) action_ids: HashMap<String, SharedString>,
}

#[derive(Default)]
pub(super) struct Live {
    by_id: HashMap<u32, Entry>,
    by_tag: HashMap<SharedString, u32>,
    order: VecDeque<u32>,
}

impl Live {
    pub(super) fn contains(&self, id: u32) -> bool {
        self.by_id.contains_key(&id)
    }

    pub(super) fn id_for(&self, tag: &SharedString) -> Option<u32> {
        self.by_tag.get(tag).copied()
    }

    pub(super) fn insert(&mut self, id: u32, entry: Entry) {
        if let Some(previous) = self.id_for(&entry.tag) {
            self.remove(previous);
        }
        self.remove(id);
        if self.order.len() == MAX_LIVE
            && let Some(&oldest) = self.order.front()
        {
            self.remove(oldest);
        }
        self.by_tag.insert(entry.tag.clone(), id);
        self.by_id.insert(id, entry);
        self.order.push_back(id);
    }

    pub(super) fn remove(&mut self, id: u32) -> Option<Entry> {
        let entry = self.by_id.remove(&id)?;
        self.by_tag.remove(&entry.tag);
        self.order.retain(|&live_id| live_id != id);
        Some(entry)
    }
}

pub(super) fn response_action_id(
    transport_id: &str,
    action_ids: &HashMap<String, SharedString>,
) -> Option<Option<SharedString>> {
    if transport_id == DEFAULT_ACTION {
        Some(None)
    } else {
        action_ids.get(transport_id).cloned().map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_action_ids_do_not_collide_with_transport_action_ids() {
        let action_ids = HashMap::from([
            ("gpui-action-0".to_string(), SharedString::from("default")),
            ("gpui-action-1".to_string(), SharedString::from("__closed")),
        ]);

        assert_eq!(response_action_id(DEFAULT_ACTION, &action_ids), Some(None));
        assert_eq!(
            response_action_id("gpui-action-0", &action_ids),
            Some(Some("default".into()))
        );
        assert_eq!(
            response_action_id("gpui-action-1", &action_ids),
            Some(Some("__closed".into()))
        );
        assert_eq!(response_action_id("unknown", &action_ids), None);
    }

    fn entry(tag: impl Into<SharedString>) -> Entry {
        Entry {
            tag: tag.into(),
            action_ids: HashMap::new(),
        }
    }

    #[test]
    fn replacement_refreshes_order_and_eviction_forgets_both_keys() {
        let mut live = Live::default();
        for id in 1..=MAX_LIVE as u32 {
            live.insert(id, entry(id.to_string()));
        }
        live.insert(300, entry("1"));
        live.insert(301, entry("new"));
        assert!(live.remove(1).is_none());
        assert!(live.remove(2).is_none());
        assert_eq!(live.id_for(&"2".into()), None);
        assert_eq!(live.id_for(&"1".into()), Some(300));
        assert_eq!(live.order.len(), MAX_LIVE);
    }

    #[test]
    fn reassigning_an_id_removes_the_previous_tag() {
        let mut live = Live::default();
        live.insert(1, entry("first"));
        live.insert(1, entry("second"));
        assert_eq!(live.id_for(&"first".into()), None);
        assert_eq!(live.remove(1).unwrap().tag, "second");
        assert_eq!(live.id_for(&"second".into()), None);
        assert!(live.order.is_empty());
    }
}
