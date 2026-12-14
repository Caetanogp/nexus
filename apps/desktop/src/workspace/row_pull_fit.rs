//! Whether a session's sidebar row has room for its pull request count ("2/3") beside the pull request's mark. The
//! row ranks its parts: the title first, then the mark, then the count. A narrow sidebar sheds the count before the
//! title shrinks under [`TITLE_KEEP`]; the mark stays, and the hover card still lists every pull request.
//!
//! The tail's parts have fixed widths, so the row's room follows from the sidebar's width alone, with no measure in a
//! frame. The count draws no wider than its text, so showing it never changes the room the next frame reads: the row
//! cannot flicker between two steps.

/// The title keeps at least this much before the count goes.
pub(super) const TITLE_KEEP: f32 = 96.;
/// One character of the row's mono hint (11px).
const CHAR: f32 = 6.6;
/// The gap between the tail's parts.
const GAP: f32 = 6.;
/// The sidebar card's inset on each side of a row.
const INSET: f32 = 8.;
/// The row's padding on each side, and its gap between the title and the tail.
const ROW_PAD: f32 = 8.;
const ROW_GAP: f32 = 8.;

/// What else a session row's tail draws, besides the pull request's mark and its count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Tail {
    /// The agent's mark.
    pub(super) agent: bool,
    /// The "local" tag.
    pub(super) local: bool,
    /// A cloud machine's state mark.
    pub(super) machine: bool,
    /// A parent's caret, with how many subsessions sit under it.
    pub(super) children: Option<usize>,
    /// The pin before the title.
    pub(super) pinned: bool,
}

impl Tail {
    /// What the tail takes without the count: its parts, the pull request's mark and the state slot.
    fn width(self) -> f32 {
        let agent = if self.agent { 12. + GAP } else { 0. };
        let local = if self.local { 40. + GAP } else { 0. };
        let machine = if self.machine { 14. + GAP } else { 0. };
        // The caret, a 4px gap, the count, and its 6px margin.
        let caret = self
            .children
            .map_or(0., |children| 12. + 4. + text(&children.to_string()) + 6.);
        let pin = if self.pinned { 12. + ROW_GAP } else { 0. };
        // The mark, then the state slot with its padding.
        agent + local + machine + caret + pin + 14. + 6. + 16.
    }
}

fn text(text: &str) -> f32 {
    text.chars().count() as f32 * CHAR
}

/// What the count takes: its gap after the mark and its text.
pub(super) fn count_width(count: &str) -> f32 {
    4. + text(count)
}

/// Whether the count fits in a row `indent` in from a sidebar `sidebar` wide, with `tail` beside it.
pub(super) fn count_fits(sidebar: f32, indent: f32, tail: Tail, count: &str) -> bool {
    let row = sidebar - 2. * INSET - indent - ROW_PAD - ROW_GAP;
    row - tail.width() - count_width(count) >= TITLE_KEEP
}

#[cfg(test)]
mod tests {
    use super::{TITLE_KEEP, Tail, count_fits};

    #[test]
    fn a_wide_sidebar_keeps_the_count() {
        assert!(count_fits(280., 24., Tail::default(), "2/3"));
    }

    #[test]
    fn a_narrow_crowded_row_sheds_the_count_before_the_title_shrinks() {
        let crowded = Tail {
            agent: true,
            local: true,
            machine: true,
            children: Some(12),
            pinned: true,
        };
        assert!(!count_fits(220., 40., crowded, "2/3"));
        assert!(count_fits(360., 24., crowded, "2/3"));
    }

    #[test]
    fn a_deeper_row_or_a_longer_count_needs_more_room() {
        let tail = Tail {
            agent: true,
            ..Tail::default()
        };
        // Find the widest sidebar that sheds a short count: a longer count or a deeper indent sheds there too.
        let edge = (200..400)
            .map(|width| width as f32)
            .find(|width| count_fits(*width, 24., tail, "2"))
            .unwrap();
        assert!(!count_fits(edge, 24., tail, "12/13"));
        assert!(!count_fits(edge, 48., tail, "2"));
    }

    #[test]
    fn the_title_keeps_its_floor_at_the_edge() {
        // At the narrowest sidebar that shows it, the count still leaves the title its floor.
        let edge = (200..400)
            .map(|width| width as f32)
            .find(|width| count_fits(*width, 24., Tail::default(), "2/3"))
            .unwrap();
        assert!(!count_fits(edge - 1., 24., Tail::default(), "2/3"));
        assert!(edge - 16. - 24. - 16. - 36. - super::count_width("2/3") >= TITLE_KEEP);
    }
}
