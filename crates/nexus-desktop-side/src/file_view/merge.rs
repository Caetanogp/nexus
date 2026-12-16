//! A line merge of the file on disk into the person's unsaved buffer (the editor's design): the other writer's lines
//! that the person did not touch land in the buffer; lines both changed, differently, overlap and are held for the
//! person to choose. The base is the text both started from (the last disk read).

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// Who wrote a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Yours,
    Theirs,
}

/// One side's change: base lines `start..end` become `lines`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk<'a> {
    start: usize,
    end: usize,
    lines: Vec<&'a str>,
    side: Side,
}

/// The merge's result: the merged text, and how many places both sides changed differently. With overlaps, `text`
/// holds each place's two versions between conflict markers (Keep both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Merged {
    pub(super) text: String,
    pub(super) overlaps: usize,
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// `side`'s changes from `base` to `changed`, adjacent edits joined into one hunk.
fn hunks<'a>(base: &[&'a str], changed: &[&'a str], side: Side) -> Vec<Hunk<'a>> {
    let mut out: Vec<Hunk<'a>> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, base, changed) {
        let (old, new) = match op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index..old_index + old_len, new_index..new_index),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index..old_index, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (old_index..old_index + old_len, new_index..new_index + new_len),
        };
        match out.last_mut() {
            // No equal line between them: one change.
            Some(last) if last.end == old.start => {
                last.end = old.end;
                last.lines.extend_from_slice(&changed[new]);
            }
            _ => out.push(Hunk {
                start: old.start,
                end: old.end,
                lines: changed[new].to_vec(),
                side,
            }),
        }
    }
    out
}

/// The base lines `start..end` with `members`' changes of `side` applied.
fn version(base: &[&str], start: usize, end: usize, members: &[&Hunk<'_>], side: Side) -> String {
    let mut out = String::new();
    let mut at = start;
    for hunk in members.iter().filter(|hunk| hunk.side == side) {
        out.extend(base[at..hunk.start].iter().copied());
        out.extend(hunk.lines.iter().copied());
        at = hunk.end;
    }
    out.extend(base[at..end].iter().copied());
    out
}

/// Merge `theirs` (the file on disk now) into `yours` (the buffer), both changed from `base`. A place joins hunks
/// that share base lines, or two insertions at one point; an insertion next to a changed line is its own place, so
/// a line added beside yours lands. Where only one side changed, that change lands; where both changed the same way,
/// it lands once; where both changed differently, it is an overlap.
pub(super) fn merge(base: &str, yours: &str, theirs: &str) -> Merged {
    let base_lines = lines(base);
    let yours_lines = lines(yours);
    let theirs_lines = lines(theirs);
    let mut all = hunks(&base_lines, &yours_lines, Side::Yours);
    all.extend(hunks(&base_lines, &theirs_lines, Side::Theirs));
    // Insertions before changes at the same line, so an insertion is not swallowed by the change after it.
    all.sort_by_key(|hunk| (hunk.start, hunk.end));
    let mut places: Vec<(usize, usize, Vec<&Hunk<'_>>)> = Vec::new();
    for hunk in &all {
        let joins = places.last().is_some_and(|(_, end, members)| {
            hunk.start < *end
                || (hunk.start == hunk.end
                    && hunk.start == *end
                    && members
                        .iter()
                        .any(|member| member.start == member.end && member.start == *end))
        });
        match places.last_mut() {
            Some((_, end, members)) if joins => {
                *end = (*end).max(hunk.end);
                members.push(hunk);
            }
            _ => places.push((hunk.start, hunk.end, vec![hunk])),
        }
    }
    let mut text = String::new();
    let mut overlaps = 0;
    let mut at = 0;
    for (start, end, members) in places {
        text.extend(base_lines[at..start].iter().copied());
        let ours = version(&base_lines, start, end, &members, Side::Yours);
        let other = version(&base_lines, start, end, &members, Side::Theirs);
        let both =
            members.iter().any(|hunk| hunk.side == Side::Yours) && members.iter().any(|hunk| hunk.side == Side::Theirs);
        if !both || ours == other {
            let side = members[0].side;
            text.push_str(&version(&base_lines, start, end, &members, side));
        } else {
            overlaps += 1;
            text.push_str("<<<<<<< Yours\n");
            push_line(&mut text, &ours);
            text.push_str("=======\n");
            push_line(&mut text, &other);
            text.push_str(">>>>>>> The agent's\n");
        }
        at = end;
    }
    text.extend(base_lines[at..].iter().copied());
    Merged { text, overlaps }
}

/// `part`, ending with a line break so a marker after it starts its own line.
fn push_line(text: &mut String, part: &str) {
    text.push_str(part);
    if !part.is_empty() && !part.ends_with('\n') {
        text.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";

    /// "The editor shows the agent's new lines": an edit on lines the person did not touch lands in the buffer.
    #[test]
    fn the_agents_edit_on_untouched_lines_lands_and_yours_stays() {
        let yours = "ONE\ntwo\nthree\nfour\nfive\n";
        let theirs = "one\ntwo\nthree\nfour\nFIVE\n";
        assert_eq!(
            merge(BASE, yours, theirs),
            Merged {
                text: "ONE\ntwo\nthree\nfour\nFIVE\n".into(),
                overlaps: 0
            }
        );
    }

    #[test]
    fn added_and_removed_lines_land_around_yours() {
        let yours = "one\ntwo (mine)\nthree\nfour\nfive\n";
        let theirs = "zero\none\ntwo\nthree\nfive\nsix\n";
        assert_eq!(
            merge(BASE, yours, theirs).text,
            "zero\none\ntwo (mine)\nthree\nfive\nsix\n"
        );
        // A line added right after your changed line is beside it, not on it.
        let theirs = "one\ntwo\nadded\nthree\nfour\nfive\n";
        let merged = merge(BASE, yours, theirs);
        assert_eq!(merged.overlaps, 0);
        assert_eq!(merged.text, "one\ntwo (mine)\nadded\nthree\nfour\nfive\n");
    }

    /// "When the agent wants lines you are editing, it holds its change and asks": the same line, changed differently.
    #[test]
    fn lines_both_changed_differently_overlap() {
        let yours = "one\ntwo (mine)\nthree\nfour\nfive\n";
        let theirs = "one\ntwo (agent)\nthree\nfour\nFIVE\n";
        let merged = merge(BASE, yours, theirs);
        assert_eq!(merged.overlaps, 1);
        assert_eq!(
            merged.text,
            "one\n<<<<<<< Yours\ntwo (mine)\n=======\ntwo (agent)\n>>>>>>> The agent's\nthree\nfour\nFIVE\n",
            "Keep both: each version of the place, and the rest merged"
        );
        // Two insertions at one point overlap too: their order is the person's call.
        let merged = merge(
            BASE,
            "one\nmine\ntwo\nthree\nfour\nfive\n",
            "one\nagent\ntwo\nthree\nfour\nfive\n",
        );
        assert_eq!(merged.overlaps, 1);
    }

    #[test]
    fn the_same_change_on_both_sides_lands_once() {
        let both = "one\nTWO\nthree\nfour\nfive\n";
        assert_eq!(
            merge(BASE, both, both),
            Merged {
                text: both.into(),
                overlaps: 0
            }
        );
    }

    #[test]
    fn empty_texts_and_a_missing_last_line_break() {
        assert_eq!(merge("", "", "").text, "");
        assert_eq!(merge("", "", "new\n").text, "new\n");
        let merged = merge("a\nb", "A\nb", "a\nB");
        assert_eq!((merged.text.as_str(), merged.overlaps), ("A\nB", 0));
        // A whole rewrite by both is one overlap, never a silent pick.
        assert_eq!(merge(BASE, "mine\n", "theirs\n").overlaps, 1);
    }
}
