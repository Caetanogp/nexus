//! A diff in the transcript with more than `TRANSCRIPT_DIFF_FOLD_LINES` changed lines folds to its file name and
//! counts: drawing thousands of rows in a session's list is slow, and a reader reads such an edit in Changes.
//! "Show diff" opens it in place and "Hide diff" folds it again; the state is kept per diff in `CodeView::shown_diffs`.

use std::collections::HashSet;

use nexus_workbench::tool_rows::Sign;

/// Above this many changed lines (added plus removed; context does not count), a diff starts folded.
pub const TRANSCRIPT_DIFF_FOLD_LINES: usize = 2000;

/// The lines a diff adds and removes.
pub fn changed_lines(rows: &[(Sign, String)]) -> (usize, usize) {
    rows.iter().fold((0, 0), |(added, removed), (sign, _)| match sign {
        Sign::Added => (added + 1, removed),
        Sign::Removed => (added, removed + 1),
        Sign::Same => (added, removed),
    })
}

/// Whether a diff with these counts folds at all.
pub fn foldable(added: usize, removed: usize) -> bool {
    added + removed > TRANSCRIPT_DIFF_FOLD_LINES
}

/// The key of diff `index` within call `call` (a MultiEdit has one diff per edit).
pub fn fold_key(call: &str, index: usize) -> String {
    format!("{call}#{index}")
}

/// What a person does to a folded or opened diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldAction {
    ShowDiff,
    HideDiff,
    OpenInChanges,
}

/// Move diff `key`'s state: folded (absent) -> expanded (present) on Show diff, back on Hide diff. Open in Changes
/// opens the Changes tool and leaves the diff as it was.
pub fn apply(shown: &mut HashSet<String>, key: &str, action: FoldAction) {
    match action {
        FoldAction::ShowDiff => {
            shown.insert(key.to_string());
        }
        FoldAction::HideDiff => {
            shown.remove(key);
        }
        FoldAction::OpenInChanges => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_workbench::tool_rows::diff_rows;

    fn lines(n: usize) -> String {
        (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n")
    }

    /// A diff that adds `n` lines between one line of context on each side.
    fn added(n: usize) -> Vec<(Sign, String)> {
        diff_rows("top\nbottom", &format!("top\n{}\nbottom", lines(n)))
    }

    fn folds(rows: &[(Sign, String)]) -> bool {
        let (added, removed) = changed_lines(rows);
        foldable(added, removed)
    }

    #[test]
    fn an_empty_diff_does_not_fold() {
        assert_eq!(changed_lines(&[]), (0, 0));
        assert!(!folds(&[]));
    }

    #[test]
    fn up_to_the_limit_stays_open_and_one_more_folds() {
        assert!(!folds(&added(1999)));
        assert!(!folds(&added(2000)), "exactly the limit stays expanded");
        assert!(folds(&added(2001)));
    }

    #[test]
    fn context_lines_do_not_count() {
        let rows = added(2000);
        assert_eq!(rows.iter().filter(|(sign, _)| *sign == Sign::Same).count(), 2);
        assert_eq!(changed_lines(&rows), (2000, 0));
        assert!(!folds(&rows));
    }

    #[test]
    fn added_and_removed_lines_both_count() {
        let rows = diff_rows(
            &lines(1000),
            &format!(
                "{}\nx",
                (1..=1001).map(|i| format!("new {i}")).collect::<Vec<_>>().join("\n")
            ),
        );
        assert_eq!(changed_lines(&rows), (1002, 1000));
        assert!(folds(&rows));
    }

    #[test]
    fn show_diff_expands_a_folded_diff() {
        let mut shown = HashSet::new();
        apply(&mut shown, "a#0", FoldAction::ShowDiff);
        assert!(shown.contains("a#0"));
    }

    #[test]
    fn hide_diff_folds_an_expanded_diff() {
        let mut shown = HashSet::from(["a#0".to_string()]);
        apply(&mut shown, "a#0", FoldAction::HideDiff);
        assert!(!shown.contains("a#0"));
    }

    #[test]
    fn open_in_changes_leaves_the_fold_as_it_was() {
        let mut folded = HashSet::new();
        apply(&mut folded, "a#0", FoldAction::OpenInChanges);
        assert!(folded.is_empty());
        let mut expanded = HashSet::from(["a#0".to_string()]);
        apply(&mut expanded, "a#0", FoldAction::OpenInChanges);
        assert!(expanded.contains("a#0"));
    }

    #[test]
    fn each_diff_keeps_its_own_state() {
        let mut shown = HashSet::new();
        apply(&mut shown, &fold_key("a", 0), FoldAction::ShowDiff);
        assert!(!shown.contains(&fold_key("a", 1)));
        assert!(!shown.contains(&fold_key("b", 0)));
    }
}
