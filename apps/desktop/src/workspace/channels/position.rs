//! Reading positions follow message identity. A new reply can move a root, and
//! the oldest root can fall out of the page while the user is still reading it.
use super::{ListOffset, ListState, Message, Pixels, ThreadSummary, px};

pub(super) struct Bookmark {
    id: String,
    offset: Pixels,
}

pub(super) trait Row: PartialEq {
    fn key(&self) -> &str;
}

impl Row for ThreadSummary {
    fn key(&self) -> &str {
        &self.message.id
    }
}

impl Row for Message {
    fn key(&self) -> &str {
        &self.id
    }
}

pub(super) fn remember(list: &ListState, rows: &[impl Row]) -> Option<Bookmark> {
    if list.is_following_tail() {
        return None;
    }
    let top = list.logical_scroll_top();
    let id = rows.get(top.item_ix)?.key().to_owned();
    Some(Bookmark {
        id,
        offset: top.offset_in_item,
    })
}

/// Avoid reset during a live refresh. In particular, reset cancels wheel input
/// and loses measured heights even when only one reaction changed.
pub(super) fn reconcile<R: Row>(list: &ListState, old: &[R], new: &[R], saved: Option<&Bookmark>) {
    let previous = remember(list, old);
    let anchor = previous.as_ref().or_else(|| old.is_empty().then_some(saved).flatten());
    let prefix = old.iter().zip(new).take_while(|(a, b)| a.key() == b.key()).count();
    let overlap = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(overlap)
        .take_while(|(a, b)| a.key() == b.key())
        .count();
    let added = new.len() - prefix - suffix;
    if old.len() != prefix + suffix || added > 0 {
        list.splice(prefix..old.len() - suffix, added);
    }
    // A changed or inserted row also affects grouping and date rules on its successor.
    for i in (0..prefix).chain(new.len() - suffix..new.len()) {
        let before = if i < prefix { i } else { old.len() - (new.len() - i) };
        if old[before] != new[i] || (i == prefix + added && prefix < old.len().max(new.len())) {
            list.remeasure_items(i..(i + 2).min(new.len()));
        }
    }
    if let Some(anchor) = anchor {
        let target = new.iter().position(|r| r.key() == anchor.id).map_or(
            ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            },
            |item_ix| ListOffset {
                item_ix,
                offset_in_item: anchor.offset,
            },
        );
        if !new.is_empty() && (list.is_following_tail() || list.logical_scroll_top() != target) {
            list.scroll_to(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{FollowMode, ListAlignment};

    #[derive(PartialEq)]
    struct TestRow(&'static str, u32);
    impl Row for TestRow {
        fn key(&self) -> &str {
            self.0
        }
    }

    fn rows(keys: &[&'static str]) -> Vec<TestRow> {
        keys.iter().map(|id| TestRow(id, 0)).collect()
    }

    #[test]
    fn updates_keep_the_same_row_and_offset_until_the_reader_returns_to_latest() {
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        let start = rows(&["a", "b", "c", "d"]);
        reconcile(&list, &[], &start, None);
        assert!(list.is_following_tail());
        list.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(15.),
        });
        let mut next = rows(&["b", "c", "d", "e"]);
        reconcile(&list, &start, &next, None);
        assert_eq!(
            list.logical_scroll_top(),
            ListOffset {
                item_ix: 1,
                offset_in_item: px(15.)
            }
        );
        let changed = rows(&["b", "c", "d", "e"]);
        next[1].1 = 5;
        reconcile(&list, &changed, &next, None);
        assert_eq!(
            list.logical_scroll_top(),
            ListOffset {
                item_ix: 1,
                offset_in_item: px(15.)
            }
        );
        let moved = rows(&["c", "b", "d", "e", "f"]);
        reconcile(&list, &next, &moved, None);
        assert_eq!(
            list.logical_scroll_top(),
            ListOffset {
                item_ix: 0,
                offset_in_item: px(15.)
            }
        );
        assert!(!list.is_following_tail());
        list.set_follow_mode(FollowMode::Tail);
        reconcile(&list, &moved, &start, None);
        assert!(list.is_following_tail());
    }

    #[test]
    fn reopening_recovers_the_saved_message_even_on_a_different_page() {
        let list = ListState::new(3, ListAlignment::Top, px(400.));
        list.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(12.),
        });
        let saved = remember(&list, &rows(&["a", "b", "c"]));
        list.reset(0);
        list.set_follow_mode(FollowMode::Tail);
        reconcile(&list, &[], &rows(&["b", "c", "d"]), saved.as_ref());
        assert_eq!(
            list.logical_scroll_top(),
            ListOffset {
                item_ix: 0,
                offset_in_item: px(12.)
            }
        );
        assert!(!list.is_following_tail());
    }
}
