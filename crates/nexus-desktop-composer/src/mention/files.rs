//! The "@" menu's files and folders, in one list. The folders are the ones the files' paths name (nexus-workbench
//! `files::list` lists files only), so no disk is read for them; each knows how many files it holds at any depth. A
//! typed word ranks files and folders together by the same score (`rank_order`). A query that ends in a folder's own
//! path and a slash lists what that folder holds, folders and files by name.

use std::collections::HashMap;
use std::sync::Arc;

use super::{FileIndex, rank_order, score};

/// A folder's files, as the "@" menu reads them.
#[derive(Default)]
pub struct MentionFiles {
    pub files: FileIndex,
    /// Each folder the files' paths name, as `a/b/`, in path order.
    folders: Vec<String>,
    folders_lower: Vec<String>,
    /// How many files each folder holds, at any depth.
    counts: HashMap<String, usize>,
}

/// A row of the files part of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    File(String),
    /// A folder's path with its slash, and how many files it holds.
    Folder(String, usize),
}

impl Entry {
    fn path(&self) -> &str {
        match self {
            Entry::File(path) | Entry::Folder(path, _) => path,
        }
    }
}

/// The last part of `path`, a folder's without its slash.
pub fn last_part(path: &str) -> &str {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    &trimmed[trimmed.rfind('/').map_or(0, |slash| slash + 1)..]
}

/// The folder `path` is in, with its slash: "" at the top.
pub fn parent(path: &str) -> &str {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    &trimmed[..trimmed.rfind('/').map_or(0, |slash| slash + 1)]
}

impl MentionFiles {
    pub fn new(paths: Arc<Vec<String>>) -> MentionFiles {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for path in paths.iter() {
            for (slash, _) in path.match_indices('/') {
                *counts.entry(path[..=slash].to_string()).or_default() += 1;
            }
        }
        let mut folders: Vec<String> = counts.keys().cloned().collect();
        folders.sort_unstable();
        let folders_lower = folders.iter().map(|folder| folder.to_lowercase()).collect();
        MentionFiles {
            files: FileIndex::new(paths),
            folders,
            folders_lower,
            counts,
        }
    }

    /// How many files the folder `path` (with its slash) holds.
    pub fn count(&self, path: &str) -> usize {
        self.counts.get(path).copied().unwrap_or(0)
    }

    /// The folder `query` names, case aside, when it ends with a slash: its own path.
    pub fn folder(&self, query: &str) -> Option<&str> {
        if !query.ends_with('/') {
            return None;
        }
        let lower = query.to_lowercase();
        let ix = self.folders_lower.iter().position(|folder| *folder == lower)?;
        Some(&self.folders[ix])
    }

    /// Files and folders that match `query`, best first, at most `limit`: the order `rank_files` gives files, with the
    /// folders scored the same way by their own name.
    pub fn rank(&self, query: &str, limit: usize) -> Vec<Entry> {
        let q = query.to_lowercase();
        let files = &self.files;
        let mut scored: Vec<(f64, Entry)> = Vec::new();
        for (ix, lower) in files.lower.iter().enumerate() {
            if let Some(score) = score(&files.paths[ix], lower, &q) {
                scored.push((score, Entry::File(files.paths[ix].clone())));
            }
        }
        for (ix, lower) in self.folders_lower.iter().enumerate() {
            let path = &self.folders[ix];
            if let Some(score) = score(path, lower, &q) {
                scored.push((score, Entry::Folder(path.clone(), self.count(path))));
            }
        }
        let order = |a: &(f64, Entry), b: &(f64, Entry)| rank_order((a.0, a.1.path()), (b.0, b.1.path()));
        if scored.len() > limit {
            scored.select_nth_unstable_by(limit, order);
            scored.truncate(limit);
        }
        scored.sort_unstable_by(order);
        scored.into_iter().map(|(_, entry)| entry).collect()
    }

    /// What the folder `path` (with its slash) holds directly, folders and files by name, at most `limit`.
    pub fn children(&self, path: &str, limit: usize) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self
            .folders
            .iter()
            .filter(|folder| folder.len() > path.len() && parent(folder) == path)
            .map(|folder| Entry::Folder(folder.clone(), self.count(folder)))
            .chain(
                self.files
                    .paths
                    .iter()
                    .filter(|file| parent(file) == path)
                    .map(|file| Entry::File(file.clone())),
            )
            .collect();
        entries.sort_by(|a, b| {
            let (a, b) = (last_part(a.path()), last_part(b.path()));
            a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
        });
        entries.truncate(limit);
        entries
    }
}
