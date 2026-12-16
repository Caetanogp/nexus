//! A jump to one of the open session's events, as the Nexus app's message search does (`message-search.tsx`,
//! `timeline-jump.ts`): the app reads older pages until the event is in the transcript, scrolls to its block and lights
//! it for [`FLASH`]. A prompt reached by a key lights the same way.

use std::time::{Duration, Instant};

/// How long a block shown by a jump stays lit (the Nexus app's `FLASH_MS`).
pub const FLASH: Duration = Duration::from_millis(1600);
/// How many frames the block is brought into view again while the rows around it are measured.
const REVEAL_FRAMES: u8 = 3;

/// A jump asked for in the open session.
#[derive(Debug)]
pub struct Jump {
    seq: i64,
    /// The lit block, as an anchor that holds while older pages land above it (the view's `shifted`), and since when.
    shown: Option<(isize, Instant)>,
    reveal: u8,
}

impl Jump {
    /// A jump to event `seq`, not in the transcript yet.
    pub fn to(seq: i64) -> Self {
        Self {
            seq,
            shown: None,
            reveal: 0,
        }
    }

    /// Event `seq`'s block, already at `anchor`: lit from now.
    pub fn lit(seq: i64, anchor: isize) -> Self {
        let mut jump = Self::to(seq);
        jump.light(anchor);
        jump
    }

    /// The event the jump goes to.
    pub fn seq(&self) -> i64 {
        self.seq
    }

    /// The lit block's anchor and since when; `None` until the block is reached.
    pub fn shown(&self) -> Option<(isize, Instant)> {
        self.shown
    }

    /// The block is reached at `anchor`: light it from now, and bring it into view for a few frames.
    pub fn light(&mut self, anchor: isize) {
        self.shown = Some((anchor, Instant::now()));
        self.reveal = REVEAL_FRAMES;
    }

    /// Whether this frame brings the block into view again; each call uses one of the frames.
    pub fn take_reveal(&mut self) -> bool {
        let reveal = self.reveal > 0;
        self.reveal = self.reveal.saturating_sub(1);
        reveal
    }
}

#[cfg(test)]
mod tests {
    use super::Jump;
    use core::prelude::v1::test;

    #[test]
    fn a_lit_jump_reveals_its_block_for_three_frames() {
        let mut jump = Jump::to(42);
        assert_eq!(jump.seq(), 42);
        assert!(jump.shown().is_none());
        assert!(!jump.take_reveal(), "nothing to reveal before the block is reached");
        jump.light(5);
        assert_eq!(jump.shown().map(|(anchor, _)| anchor), Some(5));
        assert_eq!([(); 4].map(|_| jump.take_reveal()), [true, true, true, false]);
        let lit = Jump::lit(7, -2);
        assert_eq!((lit.seq(), lit.shown().map(|(anchor, _)| anchor)), (7, Some(-2)));
    }
}
