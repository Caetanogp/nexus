//! Which page to open as an open Code session writes it (the Nexus app's `auto-page.ts`). The app's `code_pages.rs`
//! opens it.

use nexus_desktop_sessions::code::Block;

/// Which page to open as the session writes it, from its blocks as they are read (`auto-page.ts`'s `AutoPage`).
pub struct AutoPage {
    /// A session made here: every page it writes is new. Otherwise the first read is the baseline.
    fresh: bool,
    ready: bool,
    /// The last event read: only pages written after it count.
    after: i64,
}

impl AutoPage {
    pub fn new(fresh: bool) -> AutoPage {
        AutoPage {
            fresh,
            ready: false,
            after: 0,
        }
    }

    /// The page to open now, from the session's blocks read up to event `last`; None when nothing new is to open.
    pub fn observe(&mut self, blocks: &[Block], last: i64) -> Option<String> {
        if !self.ready {
            self.ready = true;
            if !self.fresh {
                self.after = last;
                return None;
            }
        }
        let after = self.after;
        self.after = self.after.max(last);
        let page_id = blocks.iter().rev().find_map(|block| match block {
            Block::Page {
                page_id,
                seq,
                written: true,
                ..
            } if *seq > after => Some(page_id.clone()),
            _ => None,
        })?;
        Some(page_id)
    }
}
