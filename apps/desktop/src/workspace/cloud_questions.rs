//! The questions before a cloud machine goes with commits that are on no remote (`cloud_view.rs`, `end_cloud`). One
//! archive can end several cloud sessions, as "Archive with subsessions" does for a tree: each machine that holds such
//! commits gets its own question. They show one at a time, oldest first, and none replaces another machine's.

use gpui_kit::SharedString;

use crate::cloud::words::End;

/// "Archive anyway" or "Delete anyway", and what it asks about.
pub(super) struct Question {
    pub(super) machine: String,
    pub(super) end: End,
    pub(super) text: SharedString,
}

/// The questions still waiting for an answer, at most one per machine.
#[derive(Default)]
pub(super) struct Questions(Vec<Question>);

impl Questions {
    /// Ask `question` after the ones already waiting. A new question about the same machine takes its old one's place.
    pub(super) fn ask(&mut self, question: Question) {
        match self.0.iter_mut().find(|waiting| waiting.machine == question.machine) {
            Some(waiting) => *waiting = question,
            None => self.0.push(question),
        }
    }

    /// Machine `machine` needs no question now: it is ending again, or the person kept it.
    pub(super) fn answered(&mut self, machine: &str) {
        self.0.retain(|waiting| waiting.machine != machine);
    }

    /// The question to show now, and how many wait in all, that one included.
    pub(super) fn first(&self) -> Option<(&Question, usize)> {
        self.0.first().map(|question| (question, self.0.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(machine: &str) -> Question {
        Question {
            machine: machine.into(),
            end: End::Archive,
            text: format!("{machine} holds commits on no remote.").into(),
        }
    }

    fn shown(questions: &Questions) -> Option<(String, usize)> {
        questions
            .first()
            .map(|(question, count)| (question.machine.clone(), count))
    }

    #[test]
    fn archiving_a_tree_with_two_unpushed_cloud_sessions_asks_about_each() {
        let mut questions = Questions::default();
        questions.ask(question("cm_parent"));
        questions.ask(question("cm_child"));
        assert_eq!(shown(&questions), Some(("cm_parent".into(), 2)));
        // Keep on the first: the second still asks.
        questions.answered("cm_parent");
        assert_eq!(shown(&questions), Some(("cm_child".into(), 1)));
        questions.answered("cm_child");
        assert_eq!(shown(&questions), None);
    }

    #[test]
    fn asking_again_about_one_machine_keeps_its_place_and_one_question() {
        let mut questions = Questions::default();
        questions.ask(question("cm_a"));
        questions.ask(question("cm_b"));
        questions.ask(Question {
            end: End::Delete,
            ..question("cm_a")
        });
        let (first, count) = questions.first().expect("a question");
        assert_eq!((first.machine.as_str(), count), ("cm_a", 2));
        assert!(matches!(first.end, End::Delete));
    }

    #[test]
    fn the_tree_tip_promises_undo_only_where_it_exists() {
        let tip = super::super::archive::ARCHIVE_TREE_TIP;
        assert!(!tip.contains("Undo brings them all back"), "{tip}");
        assert!(tip.contains("Cloud sessions are deleted with their machines"), "{tip}");
    }
}
