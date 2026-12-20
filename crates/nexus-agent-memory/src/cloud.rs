//! A cloud session's read-only copy of the person's notes.
//!
//! A cloud machine has no memory store of its own. When the app starts a cloud session on a repository, it sends the
//! notes a local session of that project reads besides the person's own: the shared notes (unless the project keeps
//! notes to its repository) and the repository's notes ([`Store::cloud_notes`]). Personal notes never leave the
//! computer. Nothing goes while shared memory, or the project's Memory, is off.
//!
//! The machine's host keeps the copy in this store's own layout ([`Store::install_copy`]) and marks it read-only. So a
//! session there reads it as a local session reads its store: in the startup index and with `recall`. Nothing writes
//! the copy. `remember`, `edit` and `forget` go to the person's app, which writes the person's own store
//! ([`tools::Session::for_cloud_write`]) and sends a fresh copy. With no app connected the machine keeps them for the next connect (`queue.rs`).
//! The copy is bounded ([`COPY_NOTES`], [`COPY_BYTES`]) and says how many notes it left out.

use std::io;

use serde::{Deserialize, Serialize};

use crate::{Entry, Repository, Scope, Sharing, Source, Store, remove, remove_dir, tools, write_atomic};

/// At most this many notes go to a cloud session: the repository's first, then the shared ones, newest first in each.
pub const COPY_NOTES: usize = 100;
/// At most this many bytes of note text go to a cloud session.
pub const COPY_BYTES: usize = 32 * 1024;
/// The copy's mark in the store's folder ([`CopyMark`]). A store with it is read-only.
const COPY_FILE: &str = "copy.json";

/// The notes the app sends to a cloud session (`host_memory`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudNotes {
    pub notes: Vec<Entry>,
    /// Notes the session would read that did not fit the copy.
    #[serde(default)]
    pub left_out: usize,
}

/// What a store that is a cloud session's copy knows about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyMark {
    #[serde(default)]
    pub left_out: usize,
}

impl Store {
    /// The copy for a cloud session on `repository` in mode `sharing`: shared and repository notes, never personal
    /// ones. None while shared memory is off or `sharing` is off.
    pub fn cloud_notes(&self, repository: Option<&Repository>, sharing: Sharing) -> io::Result<Option<CloudNotes>> {
        if sharing == Sharing::Off || !self.enabled()? {
            return Ok(None);
        }
        let mut notes: Vec<Entry> = self
            .entries_for(repository, sharing)?
            .entries
            .into_iter()
            .filter(|entry| entry.scope != Scope::Personal)
            .collect();
        // Newest first, then the repository's ahead of the shared ones. The sort is stable.
        notes.reverse();
        notes.sort_by_key(|entry| entry.scope == Scope::Shared);
        let mut copy = CloudNotes::default();
        let mut bytes = 0;
        for mut note in notes {
            if copy.notes.len() == COPY_NOTES || bytes + note.text.len() > COPY_BYTES {
                copy.left_out += 1;
                continue;
            }
            bytes += note.text.len();
            note.source = portable(note.source);
            copy.notes.push(note);
        }
        Ok(Some(copy))
    }

    /// Make this folder the read-only copy `copy` (a cloud machine's host, `host_memory`). The notes it held go, and
    /// the store reads as on. An empty copy removes it. A personal note is never kept, whatever the app sent.
    pub fn install_copy(&self, copy: &CloudNotes) -> io::Result<()> {
        if copy.notes.is_empty() {
            return self.remove_copy();
        }
        let _lock = self.lock()?;
        self.clear_notes()?;
        // Startup prompts written from the old copy may name notes the new one no longer has.
        remove_dir(&self.root.join("prompts"))?;
        for note in copy.notes.iter().filter(|note| note.scope != Scope::Personal) {
            self.write_entry(note)?;
        }
        // The mark goes before `enabled`: a reader that finds the store on also finds it read-only.
        let mark = CopyMark {
            left_out: copy.left_out,
        };
        write_atomic(&self.root.join(COPY_FILE), &serde_json::to_vec(&mark)?)?;
        write_atomic(&self.root.join("enabled"), b"")
    }

    /// Remove the copy: no note stays, and the store reads as off.
    pub fn remove_copy(&self) -> io::Result<()> {
        if !self.root.exists() {
            return Ok(());
        }
        let _lock = self.lock()?;
        remove(&self.root.join("enabled"))?;
        remove(&self.root.join(COPY_FILE))?;
        self.clear_notes()?;
        remove_dir(&self.root.join("prompts"))
    }

    /// The copy's mark, when this store is a cloud session's read-only copy.
    pub fn copy_mark(&self) -> Option<CopyMark> {
        let bytes = std::fs::read(self.root.join(COPY_FILE)).ok()?;
        Some(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// A copy takes no change.
    pub(crate) fn refuse_copy(&self) -> io::Result<()> {
        match self.copy_mark() {
            Some(_) => Err(io::Error::new(io::ErrorKind::PermissionDenied, tools::CLOUD_REFUSAL)),
            None => Ok(()),
        }
    }

    /// The memory tools' instructions for a launch on this store: on a copy, what a cloud session may do with it.
    pub fn launch_guidance(&self, server: &str, claude: bool) -> String {
        self.launch_guidance_with_names(server, tools::ToolNames::Bare, claude)
    }

    pub(crate) fn launch_guidance_with_names(&self, server: &str, names: tools::ToolNames, claude: bool) -> String {
        match self.copy_mark() {
            Some(mark) => tools::cloud_guidance(server, names, claude, mark.left_out),
            None => tools::local_guidance(server, names, claude),
        }
    }

    fn clear_notes(&self) -> io::Result<()> {
        for folder in ["personal", "shared", "repositories"] {
            remove_dir(&self.root.join(folder))?;
        }
        Ok(())
    }
}

/// A note's source without this computer's paths: an imported note keeps its agent and its file's name.
fn portable(source: Source) -> Source {
    match source {
        Source::Native { agent, file, .. } => Source::Native {
            agent,
            profile: String::new(),
            file: file.rsplit(['/', '\\']).next().unwrap_or_default().to_string(),
        },
        other => other,
    }
}

#[cfg(test)]
#[path = "cloud_tests.rs"]
mod tests;
