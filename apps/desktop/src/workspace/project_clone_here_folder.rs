//! Where the set-up dialog (`project_clone_here.rs`) clones a Gateway project: its default folder
//! (`<app data>/projects/<name>`), unless that holds something else. Then the first free sibling, `<name>-2`,
//! `<name>-3` and so on. It never clones into someone else's folder.

use std::path::{Path, PathBuf};

/// The most siblings tried before giving up on a free name.
const TRIES: usize = 100;

/// Each repository's folder in the project's folder: its name, after the owner.
pub(super) fn repo_dirs(repos: &[(String, String)]) -> Vec<String> {
    repos
        .iter()
        .map(|(_, full_name)| full_name.rsplit('/').next().unwrap_or(full_name).to_string())
        .collect()
}

/// Whether a folder holding `entries` (None: it does not exist) can be this project's copy: missing, empty, or
/// holding only this project's repository folders (`dirs`), left by an earlier set-up.
pub(super) fn usable(entries: Option<&[String]>, dirs: &[String]) -> bool {
    entries.is_none_or(|entries| entries.iter().all(|entry| dirs.contains(entry)))
}

/// The folder to clone into: `base` when usable, else the first usable `<base>-N`. `list` reads a folder's entries
/// (None when it does not exist). None when no name is free.
pub(super) fn free_folder(
    base: &Path,
    dirs: &[String],
    list: impl Fn(&Path) -> Option<Vec<String>>,
) -> Option<PathBuf> {
    let name = base.file_name()?.to_string_lossy().into_owned();
    (1..=TRIES)
        .map(|n| match n {
            1 => base.to_path_buf(),
            n => base.with_file_name(format!("{name}-{n}")),
        })
        .find(|folder| usable(list(folder).as_deref(), dirs))
}

/// A folder's entries on disk; None when it does not exist. A file in its place, or one that can't be read, counts
/// as taken.
pub(super) fn entries_on_disk(folder: &Path) -> Option<Vec<String>> {
    match std::fs::read_dir(folder) {
        Ok(read) => Some(
            read.filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect(),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(vec![String::new()]),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use super::{free_folder, repo_dirs, usable};

    fn dirs() -> Vec<String> {
        repo_dirs(&[
            ("github.com/acme/web".into(), "acme/web".into()),
            ("github.com/acme/api".into(), "acme/api".into()),
        ])
    }

    fn pick(disk: &[(&str, &[&str])]) -> Option<PathBuf> {
        let disk: HashMap<PathBuf, Vec<String>> = disk
            .iter()
            .map(|(path, entries)| (PathBuf::from(path), entries.iter().map(|e| e.to_string()).collect()))
            .collect();
        free_folder(Path::new("/data/projects/Shop"), &dirs(), |folder| {
            disk.get(folder).cloned()
        })
    }

    #[test]
    fn the_default_folder_when_it_is_missing_empty_or_already_this_project_s() {
        assert_eq!(pick(&[]), Some(PathBuf::from("/data/projects/Shop")));
        assert_eq!(
            pick(&[("/data/projects/Shop", &[])]),
            Some(PathBuf::from("/data/projects/Shop"))
        );
        assert_eq!(
            pick(&[("/data/projects/Shop", &["web"])]),
            Some(PathBuf::from("/data/projects/Shop")),
            "a set-up that stopped part way goes on"
        );
    }

    #[test]
    fn someone_else_s_folder_moves_it_to_a_free_sibling() {
        assert_eq!(
            pick(&[("/data/projects/Shop", &["notes.txt"])]),
            Some(PathBuf::from("/data/projects/Shop-2"))
        );
        assert_eq!(
            pick(&[
                ("/data/projects/Shop", &["web", ".env"]),
                ("/data/projects/Shop-2", &["other"]),
            ]),
            Some(PathBuf::from("/data/projects/Shop-3"))
        );
    }

    #[test]
    fn only_the_project_s_own_repositories_make_a_folder_usable() {
        assert!(usable(None, &dirs()));
        assert!(usable(Some(&["api".into(), "web".into()]), &dirs()));
        assert!(!usable(Some(&["src".into()]), &dirs()));
    }
}
