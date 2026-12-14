//! Which of this computer's notes a new cloud session gets, read-only (`CloudStart::memory`).
//!
//! The notes a session of the same project here would read besides the person's own: the shared notes, unless the
//! project keeps notes to its repository, and the repository's notes (`nexus_agent_memory::Store::cloud_notes`). The
//! project is this computer's project on the session's repository. With no such project, the session shares, as a new
//! project does. Nothing goes while shared memory or that project's Memory is off. The copy is read as each start
//! begins, so Try again sends what is true then.

use futures::channel::oneshot;
use nexus_agent_memory::{CloudNotes, Repository, Sharing, Store};
use serde_json::{Value, json};

use super::project_memory_menu::sharing_reply;
use super::repo_groups::repo_key;
use super::runs::Runs;
use crate::code::CodeProject;

/// The Memory choice of this computer's project on a cloud session's repository, as a start finds it.
pub(super) enum MemoryRead {
    /// No project here has the repository.
    NoProject,
    /// The project's choice, on its way.
    Read(oneshot::Receiver<Result<Value, String>>),
    /// A project has it, but its choice can't be read now (the Nexus app holds this computer's sessions).
    Unreadable,
}

impl MemoryRead {
    /// Starts reading the Memory choice of this computer's project on `repo` (a cloud start's repository URL), among
    /// `projects`. `runs` gives a project's commands (None while the Nexus app holds this computer's sessions).
    pub(super) fn start(projects: &[CodeProject], repo: &str, runs: impl FnOnce(&str) -> Option<Runs>) -> Self {
        let Some(key) = repo_key(&[repo.to_string()]) else {
            return Self::NoProject;
        };
        let Some(project) = projects.iter().find(|project| {
            project.machine.is_none() && !project.empty_workspace && repo_key(&project.remotes).as_ref() == Some(&key)
        }) else {
            return Self::NoProject;
        };
        match runs(&project.id) {
            Some(runs) => Self::Read(runs.call("wb_project_memory_sharing", json!({ "projectId": project.id }))),
            None => Self::Unreadable,
        }
    }
}

/// The copy for a cloud start on `repo`: the project's choice, then this computer's notes in it. None: no note goes.
pub(super) async fn cloud_memory(read: MemoryRead, repo: String) -> Option<CloudNotes> {
    let read = match read {
        MemoryRead::NoProject => None,
        MemoryRead::Read(answer) => Some(sharing_reply(answer).await),
        MemoryRead::Unreadable => Some(Err("unreadable".into())),
    };
    let sharing = sharing_for(read);
    tokio::task::spawn_blocking(move || copy_for(&Store::local().ok()?, &repo, sharing))
        .await
        .ok()
        .flatten()
}

/// The mode the copy follows: the project's choice; Shared, the default, when no project here has the repository; this
/// repository only when the choice can't be read, as a launch here does then.
pub(super) fn sharing_for(read: Option<Result<Sharing, String>>) -> Sharing {
    match read {
        None => Sharing::Shared,
        Some(Ok(sharing)) => sharing,
        Some(Err(_)) => Sharing::Repository,
    }
}

/// `store`'s notes for a cloud session on `repo` in `sharing`. None: memory is off, or no note applies.
pub(super) fn copy_for(store: &Store, repo: &str, sharing: Sharing) -> Option<CloudNotes> {
    let repository = Repository::from_url(repo);
    match store.cloud_notes(repository.as_ref(), sharing) {
        Ok(copy) => copy.filter(|copy| !copy.notes.is_empty()),
        Err(error) => {
            eprintln!("nexus-desktop: could not read the notes for a cloud session: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_agent_memory::{Scope, Source};

    fn agent() -> Source {
        Source::Session {
            agent: "claude".into(),
            session: "s".into(),
        }
    }

    #[test]
    fn the_copy_follows_the_projects_choice_and_shares_without_one() {
        assert_eq!(sharing_for(None), Sharing::Shared);
        for sharing in [Sharing::Off, Sharing::Repository, Sharing::Shared] {
            assert_eq!(sharing_for(Some(Ok(sharing))), sharing);
        }
        assert_eq!(sharing_for(Some(Err("lost".into()))), Sharing::Repository);
    }

    #[test]
    fn the_copy_has_the_shared_and_repository_notes_and_nothing_while_memory_is_off() {
        let tmp = tempfile::tempdir().expect("a folder");
        let store = Store::new(tmp.path().join("memory"));
        let repo = "https://github.com/acme/api";
        let key = Repository::from_url(repo).expect("a hosted repository").scope();
        // Off: nothing, even with notes.
        assert!(copy_for(&store, repo, Sharing::Shared).is_none());
        store.set_enabled(true).expect("memory on");
        // On with no note: nothing to send.
        assert!(copy_for(&store, repo, Sharing::Shared).is_none());
        store.remember(Scope::Personal, Source::Person, "Mine").expect("a note");
        store.remember(Scope::Shared, agent(), "Ours").expect("a note");
        store.remember(key, agent(), "The API's").expect("a note");
        let other = Repository::from_url("https://github.com/acme/web").expect("a hosted repository");
        store.remember(other.scope(), agent(), "The web's").expect("a note");

        let texts = |sharing| {
            let mut texts: Vec<String> = copy_for(&store, repo, sharing)
                .map(|copy| copy.notes.into_iter().map(|note| note.text).collect())
                .unwrap_or_default();
            texts.sort();
            texts
        };
        assert_eq!(texts(Sharing::Shared), ["Ours", "The API's"]);
        assert_eq!(texts(Sharing::Repository), ["The API's"]);
        assert!(texts(Sharing::Off).is_empty());
        store.set_enabled(false).expect("memory off");
        assert!(texts(Sharing::Shared).is_empty());
    }
}
