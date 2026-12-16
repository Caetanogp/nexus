//! The Changes tab's path filter: the text typed, which changed files it keeps, and what the tab says about it.
//!
//! The filter keeps a file when its path, relative to the repository, holds the typed text, in any case. Blank text is
//! no filter. Beside the field the tab shows "7 of 48"; when no file is kept, the diff gives way to one line that
//! says so and how many files clearing the filter shows. A rule with no UI, so it is plain functions and a small
//! struct (`changes.rs` wires it to the field and the diff).

/// What the filter does to the files read. Each state draws differently, so a consumer matches all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterState {
    /// No text, or no files to filter: every file shows, and no count shows.
    #[default]
    Empty,
    /// Some files are kept: "kept of total" beside the field.
    Filtering { kept: usize, total: usize },
    /// The text keeps no file: the No results line in place of the diff.
    NoMatch { total: usize },
}

/// The filter's text and its state for the files last counted. Change it only through its methods, so the two agree.
#[derive(Debug, Default)]
pub struct PathFilter {
    text: String,
    state: FilterState,
}

impl PathFilter {
    /// The person typed or changed the text: count `paths` again. False when the text is the same.
    pub fn set_text<'a>(&mut self, text: &str, paths: impl IntoIterator<Item = &'a str>) -> bool {
        if self.text == text {
            return false;
        }
        self.text = text.to_string();
        self.recount(paths);
        true
    }

    /// The files read changed (a reload, another view): the same text, counted on the new files.
    pub fn recount<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        self.state = state_of(&self.text, paths);
    }

    /// The person cleared the text, or the tab moved to another repository: every file shows.
    pub fn clear(&mut self) {
        self.text.clear();
        self.state = FilterState::Empty;
    }

    /// Whether anything is typed, blank text included: the field has text to clear.
    pub fn has_text(&self) -> bool {
        !self.text.is_empty()
    }

    pub fn state(&self) -> FilterState {
        self.state
    }

    /// Whether the diff shows the file at `path`.
    pub fn keeps(&self, path: &str) -> bool {
        matches(&self.text, path)
    }

    /// "7 of 48" beside the field; nothing with no filter.
    pub fn count_label(&self) -> Option<String> {
        count_label(self.state)
    }

    /// The line in place of the diff when the filter keeps no file.
    pub fn no_results(&self) -> Option<String> {
        no_results(self.state, &self.text)
    }
}

/// Whether `path` passes `filter`: its trimmed text, in any case, anywhere in the path. Blank text keeps every path.
pub fn matches(filter: &str, path: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || path.to_lowercase().contains(&filter.to_lowercase())
}

/// The state `filter` leaves `paths` in.
fn state_of<'a>(filter: &str, paths: impl IntoIterator<Item = &'a str>) -> FilterState {
    if filter.trim().is_empty() {
        return FilterState::Empty;
    }
    let (mut kept, mut total) = (0, 0);
    for path in paths {
        total += 1;
        kept += usize::from(matches(filter, path));
    }
    match (kept, total) {
        // Nothing read to filter: the tab's own empty state says so.
        (_, 0) => FilterState::Empty,
        (0, total) => FilterState::NoMatch { total },
        (kept, total) => FilterState::Filtering { kept, total },
    }
}

fn count_label(state: FilterState) -> Option<String> {
    match state {
        FilterState::Empty => None,
        FilterState::Filtering { kept, total } => Some(format!("{kept} of {total}")),
        FilterState::NoMatch { total } => Some(format!("0 of {total}")),
    }
}

fn no_results(state: FilterState, filter: &str) -> Option<String> {
    match state {
        FilterState::Empty | FilterState::Filtering { .. } => None,
        FilterState::NoMatch { total } => Some(format!(
            "No results: no changed file matches {}; clear the filter to see all {total}.",
            filter.trim()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{FilterState, PathFilter, matches};

    /// 48 changed files, 7 of them under `tests/`, as the design's example.
    fn forty_eight() -> Vec<String> {
        let tests = (1..=7).map(|n| format!("tests/case_{n}.rs"));
        let src = (1..=41).map(|n| format!("src/module_{n}.rs"));
        tests.chain(src).collect()
    }

    fn paths(files: &[String]) -> impl Iterator<Item = &str> {
        files.iter().map(String::as_str)
    }

    #[test]
    fn tests_slash_keeps_7_of_48() {
        let files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("tests/", paths(&files));
        assert_eq!(filter.state(), FilterState::Filtering { kept: 7, total: 48 });
        assert_eq!(filter.count_label().as_deref(), Some("7 of 48"));
        assert_eq!(filter.no_results(), None);
    }

    #[test]
    fn the_count_label_for_an_empty_a_partial_and_a_no_match_filter() {
        let files = forty_eight();
        let label = |text: &str| {
            let mut filter = PathFilter::default();
            filter.set_text(text, paths(&files));
            (filter.count_label(), filter.no_results())
        };
        assert_eq!(label(""), (None, None), "empty: no count line");
        assert_eq!(label("   "), (None, None), "blank is no filter");
        assert_eq!(label("module_4"), (Some("3 of 48".into()), None), "module_4, _40, _41");
        assert_eq!(
            label("billing/"),
            (
                Some("0 of 48".into()),
                Some("No results: no changed file matches billing/; clear the filter to see all 48.".into())
            )
        );
    }

    #[test]
    fn typing_text_moves_empty_to_filtering() {
        let files = forty_eight();
        let mut filter = PathFilter::default();
        assert_eq!(filter.state(), FilterState::Empty);
        assert!(filter.set_text("TESTS", paths(&files)));
        assert_eq!(filter.state(), FilterState::Filtering { kept: 7, total: 48 });
    }

    #[test]
    fn typing_text_that_keeps_nothing_moves_empty_to_no_match() {
        let files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("billing/", paths(&files));
        assert_eq!(filter.state(), FilterState::NoMatch { total: 48 });
    }

    #[test]
    fn changing_the_text_moves_between_filtering_and_no_match() {
        let files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("tests/", paths(&files));
        filter.set_text("tests/x", paths(&files));
        assert_eq!(filter.state(), FilterState::NoMatch { total: 48 });
        filter.set_text("tests/case_1", paths(&files));
        assert_eq!(filter.state(), FilterState::Filtering { kept: 1, total: 48 });
        assert!(
            !filter.set_text("tests/case_1", paths(&files)),
            "the same text changes nothing"
        );
    }

    #[test]
    fn changing_the_text_to_blank_moves_back_to_empty() {
        let files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("billing/", paths(&files));
        filter.set_text(" ", paths(&files));
        assert_eq!(filter.state(), FilterState::Empty);
    }

    #[test]
    fn clearing_moves_filtering_and_no_match_to_empty() {
        let files = forty_eight();
        for text in ["tests/", "billing/"] {
            let mut filter = PathFilter::default();
            filter.set_text(text, paths(&files));
            filter.clear();
            assert_eq!(filter.state(), FilterState::Empty, "{text}");
            assert!(filter.keeps("src/module_1.rs"), "{text}: every file shows");
            assert_eq!(filter.count_label(), None);
        }
    }

    #[test]
    fn a_new_file_list_while_filtered_recounts() {
        let mut files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("tests/", paths(&files));
        // The agent writes a new test: the reload counts it.
        files.push("tests/case_8.rs".into());
        filter.recount(paths(&files));
        assert_eq!(filter.state(), FilterState::Filtering { kept: 8, total: 49 });
        // Another view has no tests changed: the same text now keeps nothing.
        let other: Vec<String> = (1..=5).map(|n| format!("src/module_{n}.rs")).collect();
        filter.recount(paths(&other));
        assert_eq!(filter.state(), FilterState::NoMatch { total: 5 });
        assert_eq!(
            filter.no_results().as_deref(),
            Some("No results: no changed file matches tests/; clear the filter to see all 5.")
        );
        // And back: a list with a match leaves NoMatch.
        filter.recount(paths(&files));
        assert_eq!(filter.state(), FilterState::Filtering { kept: 8, total: 49 });
        // No files at all: the tab's own empty state shows, not a count.
        filter.recount(std::iter::empty());
        assert_eq!(filter.state(), FilterState::Empty);
    }

    #[test]
    fn switching_the_repository_resets_the_filter() {
        // The tab calls `clear` when another repository shows; the next read counts with no text.
        let files = forty_eight();
        let mut filter = PathFilter::default();
        filter.set_text("billing/", paths(&files));
        filter.clear();
        filter.recount(paths(&files));
        assert_eq!(filter.state(), FilterState::Empty);
    }

    #[test]
    fn matching_ignores_case_and_surrounding_space() {
        assert!(matches("TESTS/", "tests/case_1.rs"));
        assert!(matches(" tests/ ", "Tests/Case_1.rs"));
        assert!(!matches("tests/", "src/tests.rs"), "the slash is part of the text");
        assert!(matches("", "anything"));
    }
}
