//! Which notes the Shared memory page lists, and the words around them. No GPUI here, so the tests stay plain.

use std::collections::BTreeMap;

use nexus_agent_memory::{Counts, Entry, Scope, checkout_gone, saved_by, scope_label};

/// The pill picked above the list.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(super) enum Filter {
    #[default]
    All,
    /// Notes for all projects: the person's own and agents' shared ones.
    #[serde(alias = "Personal")]
    AllProjects,
    /// One repository's notes, by its key.
    Repository(String),
}

impl Filter {
    pub(super) fn shows(&self, scope: &Scope) -> bool {
        match (self, scope) {
            (Filter::All, _) | (Filter::AllProjects, Scope::Personal | Scope::Shared) => true,
            (Filter::Repository(key), Scope::Repository(other)) => key == other,
            _ => false,
        }
    }

    /// Where Add note saves: the picked repository, else all projects.
    pub(super) fn new_note_scope(&self) -> Scope {
        match self {
            Filter::Repository(key) => Scope::Repository(key.clone()),
            Filter::All | Filter::AllProjects => Scope::Personal,
        }
    }
}

/// A repository the page offers as a pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RepositoryPill {
    pub key: String,
    pub title: String,
    pub notes: usize,
    /// Its folder is gone from this computer ([`checkout_gone`]).
    pub gone: bool,
}

/// Every repository with notes or a known checkout, by title.
pub(super) fn repositories<'a>(entries: &'a [Entry], known: impl IntoIterator<Item = &'a str>) -> Vec<RepositoryPill> {
    let mut notes: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in entries {
        if let Scope::Repository(key) = &entry.scope {
            *notes.entry(key).or_default() += 1;
        }
    }
    for key in known {
        notes.entry(key).or_default();
    }
    let mut pills: Vec<_> = notes
        .into_iter()
        .map(|(key, notes)| {
            let scope = Scope::Repository(key.into());
            RepositoryPill {
                key: key.into(),
                title: scope_label(&scope).title,
                notes,
                gone: checkout_gone(&scope),
            }
        })
        .collect();
    pills.sort_by_key(|pill| pill.title.to_lowercase());
    pills
}

/// A row's second line: where the note applies, who saved it, and when.
pub(super) fn detail(entry: &Entry) -> String {
    detail_in(entry, &chrono::Local)
}

/// [`detail`] with the date in `zone`: the computer's own in the app.
fn detail_in<Z: chrono::TimeZone>(entry: &Entry, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let label = scope_label(&entry.scope);
    let mut parts = vec![label.title, saved_by(&entry.source)];
    let date = i64::try_from(entry.created_at)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|at| at.with_timezone(zone).format("%b %-d, %Y").to_string());
    parts.extend(date);
    parts.join(" · ")
}

/// The Forget all question, with the unreadable files it deletes too.
pub(super) fn forget_all_question(counts: &Counts, skipped: usize) -> String {
    let question = counts.forget_question();
    match skipped {
        0 => question,
        1 => format!("{question} This also deletes 1 unreadable note file."),
        many => format!("{question} This also deletes {many} unreadable note files."),
    }
}

/// What the list says when the picked pill has no notes.
pub(super) fn empty_text(filter: &Filter) -> String {
    match filter {
        Filter::All => "No notes yet. Ask an agent to remember something, or add a note.".into(),
        Filter::AllProjects => "No shared notes yet. Add a note to start.".into(),
        Filter::Repository(key) => format!(
            "No notes for {}. Shared notes still apply here.",
            scope_label(&Scope::Repository(key.clone())).title
        ),
    }
}

/// What the page says after Add note saves.
pub(super) fn saved_text(scope: &Scope) -> String {
    match scope {
        Scope::Personal | Scope::Shared => "Saved for all your projects.".into(),
        Scope::Repository(_) => format!("Saved for {}.", scope_label(scope).title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_agent_memory::Source;
    use uuid::Uuid;

    fn note(scope: Scope) -> Entry {
        Entry {
            id: Uuid::new_v4(),
            scope,
            source: Source::Person,
            created_at: 1_796_083_200,
            created_at_nanos: None,
            name: None,
            description: None,
            text: "Note".into(),
        }
    }

    #[test]
    fn pills_list_each_repository_with_notes_and_the_chosen_one() {
        let b = Scope::Repository("remote:github.com/o/b".into());
        let a = Scope::Repository("remote:github.com/o/a".into());
        let chosen = "remote:github.com/o/c";
        let entries = [note(b.clone()), note(a), note(b), note(Scope::Personal)];
        let pills = repositories(&entries, [chosen]);
        let titles: Vec<_> = pills.iter().map(|pill| (pill.title.as_str(), pill.notes)).collect();
        assert_eq!(titles, [("o/a", 1), ("o/b", 2), ("o/c", 0)]);
    }

    #[test]
    fn filters_pick_notes_and_where_new_ones_go() {
        let repo = Scope::Repository("remote:github.com/o/r".into());
        let only_repo = Filter::Repository("remote:github.com/o/r".into());
        assert!(Filter::All.shows(&repo) && Filter::All.shows(&Scope::Personal));
        assert!(Filter::AllProjects.shows(&Scope::Personal) && !Filter::AllProjects.shows(&repo));
        assert!(Filter::AllProjects.shows(&Scope::Shared) && !only_repo.shows(&Scope::Shared));
        assert!(only_repo.shows(&repo) && !only_repo.shows(&Scope::Personal));
        assert_eq!(only_repo.new_note_scope(), repo);
        assert_eq!(Filter::All.new_note_scope(), Scope::Personal);
    }

    #[test]
    fn a_rows_detail_names_scope_source_and_local_date() {
        let utc = chrono::Utc;
        assert_eq!(detail_in(&note(Scope::Personal), &utc), "Shared · You · Dec 1, 2026");
        let mut agent = note(Scope::Repository("remote:github.com/o/r".into()));
        agent.source = Source::Session {
            agent: "claude".into(),
            session: "s".into(),
        };
        assert_eq!(detail_in(&agent, &utc), "o/r · Agent · Dec 1, 2026");
        // Midnight UTC is still Nov 30 in California.
        let california = chrono::FixedOffset::west_opt(8 * 3600).expect("an offset");
        assert_eq!(detail_in(&agent, &california), "o/r · Agent · Nov 30, 2026");
        let mut imported = agent.clone();
        for (name, expected) in [("claude", "Claude Code"), ("codex", "Codex")] {
            imported.source = Source::Native {
                agent: name.into(),
                profile: String::new(),
                file: "MEMORY.md".into(),
            };
            assert_eq!(
                detail_in(&imported, &utc),
                format!("o/r · Imported from {expected} · Dec 1, 2026")
            );
        }
        agent.scope = Scope::Shared;
        assert_eq!(detail_in(&agent, &utc), "Shared · Agent · Dec 1, 2026");
    }

    #[test]
    fn forget_all_names_unreadable_files_too() {
        let counts = Counts {
            repository_notes: 0,
            repositories: 0,
            personal_notes: 1,
        };
        assert_eq!(
            forget_all_question(&counts, 2),
            "Forget 1 shared note? This also deletes 2 unreadable note files."
        );
        assert_eq!(forget_all_question(&counts, 0), "Forget 1 shared note?");
    }
}
