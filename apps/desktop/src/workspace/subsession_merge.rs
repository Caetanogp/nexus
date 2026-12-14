//! A subsession's work back into its parent, from the desktop (board P4, and P1 steps 5-6): merge it into the branch
//! where the parent works, review its branch's diff, discard it, keep one attempt of a fan-out, or stop the attempts
//! still working. The core does the git and the archive (`nexus_workbench::linked::merge`, through
//! `wb_subsession_merge`, `wb_subsession_keep` and `wb_subsession_discard`), on the session's own host. What the
//! person reads after is a note over the composer, and a discard's notice offers Undo, as any archive does
//! (`archive.rs`). The words are plain functions below, with tests.

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::notice::{self, archived_text};
use nexus_workbench::changes_source::ChangesSource;
use nexus_workbench::linked::merge::{Kept, MergeOutcome};
use serde_json::{Value, json};

use super::Workspace;
use super::notice_host::NoticeDo;

/// How many conflicting paths a note names before "and N more".
const PATHS_NAMED: usize = 3;

/// The paths a conflict names: "a.rs, b.rs and c.rs", or the first few "and 4 more".
pub(super) fn paths_text(paths: &[String]) -> String {
    let named: Vec<&str> = paths.iter().take(PATHS_NAMED).map(String::as_str).collect();
    let more = paths.len().saturating_sub(PATHS_NAMED);
    match (named.as_slice(), more) {
        ([], _) => String::new(),
        ([one], 0) => (*one).to_string(),
        (named, 0) => {
            let (last, rest) = named.split_last().map_or(("", &[][..]), |(last, rest)| (*last, rest));
            format!("{} and {last}", rest.join(", "))
        }
        (named, more) => format!("{} and {more} more", named.join(", ")),
    }
}

/// What the person reads after a merge of subsession `title`.
pub(super) fn merge_note(title: &str, outcome: &MergeOutcome) -> String {
    match outcome {
        MergeOutcome::Merged { into, .. } => format!("Merged \u{201c}{title}\u{201d} into {into}."),
        MergeOutcome::UpToDate { into, .. } => format!("{into} already has everything \u{201c}{title}\u{201d} did."),
        MergeOutcome::Conflict { into, paths, .. } => format!(
            "Couldn\u{2019}t merge \u{201c}{title}\u{201d}: it conflicts with {into} in {}. The merge was undone, so {into} is as it was.",
            paths_text(paths)
        ),
    }
}

/// What the person reads when the merge was refused before git ran: the core says why.
pub(super) fn refused_note(title: &str, error: &str) -> String {
    format!("Couldn\u{2019}t merge \u{201c}{title}\u{201d}: {error}")
}

impl Workspace {
    /// The title the app shows for session `id`, else a stand-in.
    fn subsession_title(&self, id: &str) -> String {
        self.session_by_id(id)
            .map_or_else(|| "the subsession".to_string(), |session| session.title.clone())
    }

    /// Calls `call` on subsession `child`'s host, then hands the answer to `then` while the same screen shows.
    fn subsession_call(
        &mut self,
        call: &'static str,
        child: String,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
    ) {
        let Some(runs) = self.runs(&child) else {
            self.refuse_read_only(cx);
            return;
        };
        let scope = self.code_scope.clone();
        let answer = runs.call(call, json!({ "threadId": child }));
        cx.spawn(async move |this, cx| {
            let answer = answer
                .await
                .unwrap_or_else(|_| Err("The command's answer was lost. Read the session before retrying.".into()));
            if let Err(error) = this.update(cx, |this, cx| {
                if this.code_scope != scope {
                    return;
                }
                then(this, answer, cx);
                this.refresh_code(cx);
                cx.notify();
            }) {
                log::warn!("subsession {call}: {error}");
            }
        })
        .detach();
    }

    /// Merge into this branch: subsession `child`'s branch into the branch where its parent works.
    pub(super) fn merge_subsession(&mut self, child: String, cx: &mut Context<Self>) {
        let title = self.subsession_title(&child);
        self.subsession_call("wb_subsession_merge", child, cx, move |this, answer, cx| {
            let note = match answer
                .and_then(|value| serde_json::from_value::<MergeOutcome>(value).map_err(|e| e.to_string()))
            {
                Ok(outcome) => merge_note(&title, &outcome),
                Err(error) => refused_note(&title, &error),
            };
            this.composer.set_note(Some(note.into()), cx);
        });
    }

    /// Keep this one: merge attempt `child`, then discard its siblings; their notice offers Undo.
    pub(super) fn keep_subsession(&mut self, child: String, cx: &mut Context<Self>) {
        let title = self.subsession_title(&child);
        self.subsession_call("wb_subsession_keep", child, cx, move |this, answer, cx| {
            match answer.and_then(|value| serde_json::from_value::<Kept>(value).map_err(|e| e.to_string())) {
                Ok(kept) => {
                    this.composer.set_note(Some(merge_note(&title, &kept.merge).into()), cx);
                    if !kept.discarded.is_empty() {
                        let titles: Vec<String> = kept.discarded.iter().map(|id| this.subsession_title(id)).collect();
                        this.show_notice(
                            archived_text(&titles),
                            Some(("Undo", NoticeDo::Restore(kept.discarded))),
                            notice::UNDO,
                            cx,
                        );
                    }
                }
                Err(error) => this.composer.set_note(Some(refused_note(&title, &error).into()), cx),
            }
        });
    }

    /// Discard: stop subsession `child` if it runs, then archive it, with Undo. Its branch stays for the cleanup rules.
    pub(super) fn discard_subsession(&mut self, child: String, cx: &mut Context<Self>) {
        let title = self.subsession_title(&child);
        let id = child.clone();
        self.subsession_call(
            "wb_subsession_discard",
            child,
            cx,
            move |this, answer, cx| match answer {
                Ok(_) => {
                    this.show_notice(
                        archived_text(&[title]),
                        Some(("Undo", NoticeDo::Restore(vec![id]))),
                        notice::UNDO,
                        cx,
                    );
                }
                Err(error) => this.composer.set_note(
                    Some(format!("Couldn\u{2019}t discard \u{201c}{title}\u{201d}: {error}").into()),
                    cx,
                ),
            },
        );
    }

    /// Review diff: subsession `child`'s branch against its base, in its Changes view (the Workbench's diff).
    pub(super) fn review_subsession_diff(&mut self, child: String, window: &mut Window, cx: &mut Context<Self>) {
        // #778: switch to open_subsession_beside
        self.open_code(&child, window, cx);
        self.focus_changes(ChangesSource::Branch, None, window, cx);
    }

    /// Stop all: every attempt in `ids` that still works. Each stops as its own Stop does.
    pub(super) fn stop_subsessions(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        for id in ids {
            match self.runs(&id) {
                Some(runs) => runs.stop(id),
                None => self.refuse_read_only(cx),
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{MergeOutcome, merge_note, paths_text, refused_note};

    fn paths(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn a_conflict_names_a_few_paths_then_how_many_more() {
        assert_eq!(paths_text(&paths(&["a.rs"])), "a.rs");
        assert_eq!(paths_text(&paths(&["a.rs", "b.rs"])), "a.rs and b.rs");
        assert_eq!(paths_text(&paths(&["a.rs", "b.rs", "c.rs"])), "a.rs, b.rs and c.rs");
        assert_eq!(paths_text(&paths(&["a", "b", "c", "d", "e"])), "a, b, c and 2 more");
    }

    #[test]
    fn each_outcome_reads_as_what_happened_to_the_parents_branch() {
        let merged = MergeOutcome::Merged {
            branch: "nexus/fix-a1b2".into(),
            into: "main".into(),
            commit: "abc".into(),
        };
        assert_eq!(
            merge_note("Fix it", &merged),
            "Merged \u{201c}Fix it\u{201d} into main."
        );
        let same = MergeOutcome::UpToDate {
            branch: "nexus/fix-a1b2".into(),
            into: "main".into(),
        };
        assert_eq!(
            merge_note("Fix it", &same),
            "main already has everything \u{201c}Fix it\u{201d} did."
        );
        let conflict = MergeOutcome::Conflict {
            branch: "nexus/fix-a1b2".into(),
            into: "main".into(),
            paths: paths(&["src/totals.rs"]),
        };
        assert_eq!(
            merge_note("Fix it", &conflict),
            "Couldn\u{2019}t merge \u{201c}Fix it\u{201d}: it conflicts with main in src/totals.rs. The merge was undone, \
             so main is as it was."
        );
        assert_eq!(
            refused_note("Fix it", "The parent's agent is in a turn."),
            "Couldn\u{2019}t merge \u{201c}Fix it\u{201d}: The parent's agent is in a turn."
        );
    }
}
