//! Files the open-files limit closed (`tabs.rs`, `MAX_FILE_TABS`): kept per session, newest first, so the file picker
//! offers them again under "Recently closed" (`workspace/file_picker.rs`).

/// How many closed files a session remembers. Older ones drop.
pub(crate) const MAX_RECENT: usize = 20;

/// Note that the limit closed `path`: it moves to the front, once, and the list keeps [`MAX_RECENT`].
pub(super) fn closed(recent: &mut Vec<String>, path: String) {
    recent.retain(|kept| *kept != path);
    recent.insert(0, path);
    recent.truncate(MAX_RECENT);
}

/// Note that `path` opened again: it is no longer closed.
pub(super) fn reopened(recent: &mut Vec<String>, path: &str) {
    recent.retain(|kept| kept != path);
}

/// The picker's rows with nothing typed ("Go to file, recent first"): the recently closed files, then the changed ones
/// that are not among them, then the rest of `ranked`, each file once. `recent` and `changed` hold only files still in
/// the folder. Also answers how many changed rows show.
pub fn recent_then_changed(recent: &[String], changed: &[String], ranked: Vec<String>) -> (Vec<String>, usize) {
    let mut rows = recent.to_vec();
    let before = rows.len();
    rows.extend(changed.iter().filter(|path| !recent.contains(path)).cloned());
    let changed_rows = rows.len() - before;
    rows.extend(
        ranked
            .into_iter()
            .filter(|path| !recent.contains(path) && !changed.contains(path)),
    );
    (rows, changed_rows)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_closed_file_comes_first_once_and_the_list_keeps_twenty() {
        let mut recent = Vec::new();
        closed(&mut recent, "a.rs".into());
        closed(&mut recent, "b.rs".into());
        assert_eq!(recent, ["b.rs", "a.rs"], "newest first");
        closed(&mut recent, "a.rs".into());
        assert_eq!(recent, ["a.rs", "b.rs"], "closed again: it moves up, once");
        for n in 0..MAX_RECENT {
            closed(&mut recent, format!("{n}.rs"));
        }
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!(recent[0], format!("{}.rs", MAX_RECENT - 1));
        assert!(!recent.contains(&"b.rs".to_string()), "the oldest drop");
    }

    #[test]
    fn a_reopened_file_leaves_the_list() {
        let mut recent = vec!["a.rs".to_string(), "b.rs".to_string()];
        reopened(&mut recent, "a.rs");
        assert_eq!(recent, ["b.rs"]);
        reopened(&mut recent, "c.rs");
        assert_eq!(recent, ["b.rs"]);
    }

    #[test]
    fn the_picker_lists_recently_closed_files_first_without_repeating_them() {
        let ranked = vec!["a.rs".to_string(), "b.rs".to_string(), "c.rs".to_string()];
        assert_eq!(
            recent_then_changed(&["c.rs".into(), "a.rs".into()], &[], ranked.clone()),
            (vec!["c.rs".to_string(), "a.rs".into(), "b.rs".into()], 0)
        );
        assert_eq!(recent_then_changed(&[], &[], ranked.clone()), (ranked, 0));
    }

    /// ⌘P lists Recent, then Changed, then the rest, each file once.
    #[test]
    fn the_picker_lists_changed_files_after_recent_ones() {
        let ranked: Vec<String> = ["a.rs", "b.rs", "c.rs", "d.rs"].map(String::from).to_vec();
        let (rows, changed) = recent_then_changed(&["c.rs".into()], &["d.rs".into(), "c.rs".into()], ranked);
        assert_eq!(rows, ["c.rs", "d.rs", "a.rs", "b.rs"]);
        assert_eq!(changed, 1, "a recent file is not repeated under Changed");
    }
}
