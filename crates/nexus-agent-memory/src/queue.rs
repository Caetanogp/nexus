//! A cloud session's note changes made while no app of the person's is connected.
//!
//! The machine's host keeps each change on its own disk ([`ChangeQueue`]) and shows it in the notes' copy at once
//! ([`CloudNotes::with_queued`]), so `recall` there sees it. At the next connect the person's app takes the changes in
//! order and writes each one to the person's own store ([`Store::apply_queued`]).
//!
//! - Each change has an id. The host removes it only after the app said it is done. The app's store remembers the ids
//!   it applied, so a change whose answer got lost is not applied again. A queued note keeps its change's id.
//! - The person's version wins. An edit or a forget carries a fingerprint of the note as the agent saw it. When the
//!   note reads otherwise now, or is gone, the change is left out and the person's note stays as it is.
//! - A personal note is never queued, changed or deleted here.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{CloudNotes, Entry, Repository, Scope, Sharing, Source, Store, hash, now, remove, tools, write_atomic};

/// At most this many changes wait on a machine.
pub const QUEUE_CHANGES: usize = 100;
/// At most this many bytes wait on a machine, as the queue's file holds them.
pub const QUEUE_BYTES: usize = 64 * 1024;
/// The ids of the queued changes this store applied, newest last.
const APPLIED_FILE: &str = "cloud-changes.json";
/// How many of them the store remembers. Each machine has at most one change applied and not yet removed from its
/// queue, so this covers far more machines than a person has.
const APPLIED_KEPT: usize = 1000;

/// One change that waits for the person's app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedChange {
    /// The change's id, and the note's for a [`Change::Remember`].
    pub id: Uuid,
    /// The session that made it, and its agent.
    pub session: String,
    pub agent: String,
    /// When it was made, as [`Entry::created_at`].
    pub created_at: u64,
    pub created_at_nanos: u32,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Remember {
        text: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        /// The scope the agent asked for. None follows the project's choice, which only the person's app knows.
        #[serde(default)]
        scope: Option<Scope>,
    },
    Edit {
        note: Uuid,
        text: String,
        /// The note's fingerprint before the edit.
        base: String,
    },
    Forget {
        note: Uuid,
        base: String,
    },
}

/// What the person's store did with a queued change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The store has the change, from now or from an earlier try.
    Done,
    /// The change was left out, and why. The person's notes are as they were.
    LeftOut(String),
}

/// What a change does to the note it names.
enum Step {
    Nothing,
    Write(Entry),
    Remove,
    /// The note is not as the agent saw it.
    Conflict(&'static str),
}

/// What tells whether a note changed since an agent saw it: its words, not where it is kept.
fn fingerprint(note: &Entry) -> String {
    let text = note.text.replace("\r\n", "\n");
    hash(&json!([note.name, note.description, text]).to_string())
}

impl QueuedChange {
    /// The change in a call of tool `name` with `arguments`, by `agent` in `session`, on the machine's `notes`. It
    /// refuses what the person's app would refuse whatever the project's choice is.
    pub fn from_call(
        name: &str,
        arguments: &Value,
        notes: &[Entry],
        repository: Option<&Repository>,
        (agent, session): (&str, &str),
    ) -> Result<Self, String> {
        let text = || {
            let text = arguments["text"].as_str().ok_or(tools::NO_TEXT)?;
            crate::valid_text(text)
                .map(str::to_string)
                .map_err(|error| error.to_string())
        };
        // Only a note the copy holds: without its fingerprint, the change could overwrite the person's version.
        let seen = || {
            let id = tools::note_id(arguments)?;
            let note = notes.iter().find(|note| note.id == id).ok_or(tools::NOT_FOUND)?;
            Ok::<_, String>((id, fingerprint(note)))
        };
        let change = match name {
            "remember" => Change::Remember {
                text: text()?,
                name: tools::optional_string(arguments, "name")?.map(str::to_owned),
                description: tools::optional_string(arguments, "description")?.map(str::to_owned),
                scope: match tools::optional_string(arguments, "scope")? {
                    None => None,
                    Some("shared") => Some(Scope::Shared),
                    Some("repository") => Some(repository.map(Repository::scope).ok_or(tools::NO_REPOSITORY)?),
                    Some("personal") => return Err(tools::PERSONAL_REFUSAL.into()),
                    Some(_) => return Err(tools::CHOOSE_SCOPE.into()),
                },
            },
            "edit" => {
                let (note, base) = seen()?;
                Change::Edit {
                    note,
                    text: text()?,
                    base,
                }
            }
            "forget" => {
                let (note, base) = seen()?;
                Change::Forget { note, base }
            }
            _ => return Err("Unknown shared memory tool.".into()),
        };
        let at = now();
        Ok(Self {
            id: Uuid::new_v4(),
            session: session.into(),
            agent: agent.into(),
            created_at: at.as_secs(),
            created_at_nanos: at.subsec_nanos(),
            change,
        })
    }

    /// The note the change is about.
    pub fn note(&self) -> Uuid {
        match self.change {
            Change::Remember { .. } => self.id,
            Change::Edit { note, .. } | Change::Forget { note, .. } => note,
        }
    }

    /// What the change does, given the note it names as it is now. A queued `remember` is kept in `scope`.
    fn step(&self, current: Option<&Entry>, scope: Scope) -> Step {
        match (&self.change, current) {
            (Change::Remember { .. }, Some(_)) | (Change::Forget { .. }, None) => Step::Nothing,
            (
                Change::Remember {
                    text,
                    name,
                    description,
                    ..
                },
                None,
            ) => Step::Write(Entry {
                id: self.id,
                scope,
                source: Source::Session {
                    agent: self.agent.clone(),
                    session: self.session.clone(),
                },
                created_at: self.created_at,
                created_at_nanos: Some(self.created_at_nanos),
                name: name.clone(),
                description: description.clone(),
                text: text.clone(),
            }),
            (Change::Edit { .. }, None) => Step::Conflict("the note is gone"),
            (Change::Edit { text, base, .. }, Some(note)) => {
                let edited = Entry {
                    text: text.clone(),
                    ..note.clone()
                };
                if fingerprint(note) == fingerprint(&edited) {
                    Step::Nothing
                } else if fingerprint(note) == *base {
                    Step::Write(edited)
                } else {
                    Step::Conflict("the note changed since")
                }
            }
            (Change::Forget { base, .. }, Some(note)) if fingerprint(note) == *base => Step::Remove,
            (Change::Forget { .. }, Some(_)) => Step::Conflict("the note changed since"),
        }
    }
}

impl CloudNotes {
    /// These notes with the changes that still wait, as `recall` on the machine shows them. Adding the same changes
    /// twice changes nothing more.
    pub fn with_queued(mut self, changes: &[QueuedChange]) -> Self {
        for queued in changes {
            let at = self.notes.iter().position(|note| note.id == queued.note());
            let scope = match &queued.change {
                Change::Remember { scope: Some(scope), .. } => scope.clone(),
                _ => Scope::Shared,
            };
            match (queued.step(at.map(|at| &self.notes[at]), scope), at) {
                (Step::Write(note), Some(at)) => self.notes[at] = note,
                (Step::Write(note), None) => self.notes.push(note),
                (Step::Remove, Some(at)) => drop(self.notes.remove(at)),
                _ => {}
            }
        }
        self
    }
}

impl Store {
    /// The notes of this read-only copy, to add queued changes to. Empty while the app sent none.
    pub fn copied_notes(&self) -> io::Result<CloudNotes> {
        match self.copy_mark() {
            Some(mark) if self.enabled()? => Ok(CloudNotes {
                notes: self.all_entries()?.entries,
                left_out: mark.left_out,
            }),
            _ => Ok(CloudNotes::default()),
        }
    }

    /// Writes a cloud session's queued change to the person's own store, in mode `sharing` for `repository`: the rules
    /// of [`tools::Session::for_cloud_write`], and once only. A `shared` note goes to the repository while the project
    /// keeps its notes there: the agent could not know. An error means the change was not judged: it may be tried again.
    pub fn apply_queued(
        &self,
        queued: &QueuedChange,
        repository: Option<&Repository>,
        sharing: Sharing,
    ) -> io::Result<Applied> {
        let left_out = |why: &str| Ok(Applied::LeftOut(why.into()));
        self.refuse_copy()?;
        if sharing == Sharing::Off {
            return left_out("the project's Memory is off");
        }
        if !self.enabled()? {
            return left_out("shared memory is off");
        }
        let _lock = self.lock()?;
        if !self.enabled()? {
            return left_out("shared memory is off");
        }
        let mut applied = self.applied_changes()?;
        if applied.contains(&queued.id) {
            return Ok(Applied::Done);
        }
        let (current, scope) = match &queued.change {
            Change::Remember { scope, .. } => {
                let scope = match (scope, sharing) {
                    (Some(Scope::Personal), _) => return left_out("only the person saves personal notes"),
                    (Some(Scope::Shared) | None, Sharing::Shared) => Scope::Shared,
                    _ => match repository {
                        Some(repository) => repository.scope(),
                        None => return left_out("the session has no hosted repository"),
                    },
                };
                // Wherever the person moved it meanwhile.
                (self.find_anywhere(queued.id)?, scope)
            }
            Change::Edit { note, .. } | Change::Forget { note, .. } => {
                let seen = self.read_entries_with_issues(repository, sharing)?.entries;
                let note = seen
                    .into_iter()
                    .find(|entry| entry.id == *note && entry.scope != Scope::Personal);
                (note, Scope::Shared)
            }
        };
        match queued.step(current.as_ref(), scope) {
            Step::Conflict(why) => return left_out(why),
            Step::Nothing => {}
            Step::Write(note) => self.write_entry(&note)?,
            Step::Remove => {
                if let Some(note) = &current {
                    remove(&self.entry_dir(&note.scope).join(format!("{}.md", note.id)))?;
                }
            }
        }
        // After the write: a crash between the two tries the change again, and `step` finds it done.
        applied.push(queued.id);
        let first = applied.len().saturating_sub(APPLIED_KEPT);
        write_atomic(&self.root.join(APPLIED_FILE), &serde_json::to_vec(&applied[first..])?)?;
        Ok(Applied::Done)
    }

    fn applied_changes(&self) -> io::Result<Vec<Uuid>> {
        match std::fs::read(self.root.join(APPLIED_FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

/// The changes that wait on a machine, oldest first, in one file (0600, replaced whole). One host uses it at a time.
#[derive(Clone, Debug)]
pub struct ChangeQueue {
    path: PathBuf,
}

impl ChangeQueue {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn changes(&self) -> io::Result<Vec<QueuedChange>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Adds `change` at the end, on disk before this returns. Refuses past the bounds: with [`tools::TOO_LARGE`]
    /// when the change alone is, else with [`tools::QUEUE_FULL`].
    pub fn push(&self, change: QueuedChange) -> Result<(), String> {
        let failed = |error: &dyn std::fmt::Display| format!("The note was not saved: {error}");
        let mut changes = self.changes().map_err(|error| failed(&error))?;
        let alone = serde_json::to_vec(std::slice::from_ref(&change)).map_err(|error| failed(&error))?;
        if alone.len() > QUEUE_BYTES {
            return Err(tools::TOO_LARGE.into());
        }
        changes.push(change);
        let bytes = serde_json::to_vec(&changes).map_err(|error| failed(&error))?;
        if changes.len() > QUEUE_CHANGES || bytes.len() > QUEUE_BYTES {
            return Err(tools::QUEUE_FULL.into());
        }
        write_atomic(&self.path, &bytes)
            .and_then(|()| sync_parent(&self.path))
            .map_err(|error| failed(&error))
    }

    /// The app is done with change `id`: it goes, on disk before this returns. One that is gone already changes
    /// nothing.
    pub fn done(&self, id: Uuid) -> io::Result<()> {
        self.done_with(id, sync_parent)
    }

    /// [`Self::done`], with `sync` for the folder sync. A change that is gone already still syncs the folder: an
    /// earlier try may have removed it and then failed to sync.
    fn done_with(&self, id: Uuid, sync: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
        let mut changes = self.changes()?;
        let before = changes.len();
        changes.retain(|change| change.id != id);
        if changes.len() == before {
            return match sync(&self.path) {
                // No folder: nothing was ever queued here, so nothing can come back.
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                synced => synced,
            };
        }
        if changes.is_empty() {
            remove(&self.path)?;
        } else {
            write_atomic(&self.path, &serde_json::to_vec(&changes)?)?;
        }
        sync(&self.path)
    }
}

/// Makes the folder that holds `path` keep its latest rename or removal through a crash. A file's own sync does not:
/// without this, a crash can bring back the queue as it was before.
fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the queue's file has no folder"))?;
    // Windows cannot open a folder as a file; its renames are written through.
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = parent;
    Ok(())
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
