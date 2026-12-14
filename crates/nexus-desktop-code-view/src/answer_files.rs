//! The files each ended turn of the open Code session changed, read once per turn for the row of links at the top of
//! its answer (the app's `answer_links.rs`).

use std::collections::HashMap;

use nexus_workbench::turn_files::TurnFile;

/// The turns' files read so far, by turn; None while one is being read.
#[derive(Default)]
pub struct AnswerFiles(HashMap<i64, Option<Vec<TurnFile>>>);

impl AnswerFiles {
    /// Turn `turn`'s files are read, or being read.
    pub fn asked(&self, turn: i64) -> bool {
        self.0.contains_key(&turn)
    }

    /// Turn `turn`'s files are being read.
    pub fn reading(&mut self, turn: i64) {
        self.0.insert(turn, None);
    }

    /// Turn `turn`'s files came back.
    pub fn read(&mut self, turn: i64, files: Vec<TurnFile>) {
        self.0.insert(turn, Some(files));
    }

    /// Turn `turn`'s files, once read.
    pub fn files(&self, turn: i64) -> Option<Vec<TurnFile>> {
        self.0.get(&turn).cloned().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::AnswerFiles;
    use core::prelude::v1::test;

    #[test]
    fn a_turn_is_asked_once_and_shows_its_files_once_read() {
        let mut files = AnswerFiles::default();
        assert!(!files.asked(3));
        files.reading(3);
        assert!(files.asked(3));
        assert_eq!(files.files(3), None, "nothing shows while the read runs");
        files.read(3, Vec::new());
        assert_eq!(files.files(3), Some(Vec::new()));
    }
}
