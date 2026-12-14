//! The project's folder for one run of a cloud machine's setup script: a folder made for the run, with a link to each
//! of the project's repositories under its folder name. The script runs there. It reaches a repository with
//! `cd <folder>`, and a loop over `*/` (as the Nexus default does) finds every repository and nothing else.
//!
//! The repositories stay where they were cloned, side by side in the home folder. That folder stays closed to the
//! setup's own user ([`crate::setup_user`]): the user may pass through it, but never list it. A loop run in the home
//! folder would find nothing, so the run gets this folder instead.
//!
//! The host makes the folder under `/tmp` (the system's temporary folder in tests), readable by every user and
//! writable by the host alone. It removes the folder after the run: the links only, never what they point at.

use std::path::{Path, PathBuf};

/// The folder the project's folder is made in: `/tmp` for a run as the setup's user, which cannot reach a temporary
/// folder inside the host's home.
pub(crate) fn parent(separate: bool) -> PathBuf {
    if separate {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// The project's folder of one run. Dropping it removes it.
pub(crate) struct ProjectFolder(PathBuf);

impl ProjectFolder {
    /// Makes the folder for run `run_id` under `parent`, with a link to each of `repos` under its folder name. A folder
    /// of that name already there is an error: the run never takes one another process made.
    pub(crate) fn make(parent: &Path, run_id: &str, repos: &[&Path]) -> std::io::Result<ProjectFolder> {
        let path = parent.join(format!("nexus-project-{run_id}"));
        std::fs::create_dir(&path)?;
        let folder = ProjectFolder(path);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o755))?;
        }
        for repo in repos {
            let name = repo
                .file_name()
                .ok_or_else(|| std::io::Error::other(format!("{} has no folder name", repo.display())))?;
            link(repo, &folder.0.join(name))?;
        }
        Ok(folder)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ProjectFolder {
    fn drop(&mut self) {
        // `remove_dir_all` removes a link itself, never what it points at.
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("nexus-workbench: could not remove {}: {error}", self.0.display());
        }
    }
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("a project's folder needs Unix"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn links_each_repository_by_its_folder_name_and_removes_only_the_links() {
        let root = std::env::temp_dir().join(format!("wb-project-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (web, api) = (root.join("home/web"), root.join("home/api"));
        for repo in [&web, &api] {
            std::fs::create_dir_all(repo).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(repo.join("README"), "kept").unwrap_or_else(|e| panic!("{e}"));
        }
        let folder = ProjectFolder::make(&root, "run1", &[&web, &api]).unwrap_or_else(|e| panic!("{e}"));
        let path = folder.path().to_path_buf();
        let mut names: Vec<String> = std::fs::read_dir(&path)
            .unwrap_or_else(|e| panic!("{e}"))
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["api", "web"]);
        assert!(path.join("web/README").is_file());
        // A second run with the same id never takes the folder.
        assert!(ProjectFolder::make(&root, "run1", &[&web]).is_err());
        drop(folder);
        assert!(!path.exists());
        assert!(web.join("README").is_file() && api.join("README").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
