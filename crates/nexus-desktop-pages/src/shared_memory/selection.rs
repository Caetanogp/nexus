use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use nexus_agent_memory::{Repository, Scope};
use serde::{Deserialize, Serialize};

use super::filter::Filter;

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct Selection {
    pub filter: Filter,
    added: BTreeMap<String, BTreeSet<PathBuf>>,
    #[serde(alias = "active")]
    remembered: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
struct SavedFolder {
    filter: Filter,
    folders: BTreeMap<String, PathBuf>,
}

impl Selection {
    pub fn read(file: &Path) -> Self {
        let Ok(bytes) = std::fs::read(file) else {
            return Self::default();
        };
        let mut saved = if let Ok(saved) = serde_json::from_slice(&bytes) {
            saved
        } else if let Ok(SavedFolder { filter, folders }) = serde_json::from_slice(&bytes) {
            Self {
                filter,
                added: folders
                    .iter()
                    .map(|(key, path)| (key.clone(), BTreeSet::from([path.clone()])))
                    .collect(),
                remembered: folders,
            }
        } else {
            let mut selection = Self::default();
            if let Ok(folder) = serde_json::from_slice::<PathBuf>(&bytes) {
                let _ = selection.choose_folder(&folder);
            }
            return selection;
        };

        // Older selections can point to linked worktrees.
        let main = |path: PathBuf| Repository::primary_checkout(&path).unwrap_or(path);
        for path in saved.remembered.values_mut() {
            *path = main(std::mem::take(path));
        }
        for paths in saved.added.values_mut() {
            *paths = std::mem::take(paths).into_iter().map(main).collect();
        }
        saved
    }

    pub fn write(&mut self, file: &Path) -> io::Result<()> {
        let present = |path: &Path| !matches!(path.try_exists(), Ok(false));
        self.added.retain(|_, folders| {
            folders.retain(|folder| present(folder));
            !folders.is_empty()
        });
        self.remembered.retain(|_, folder| present(folder));
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        nexus_desktop_core::atomic_file::write_atomic_private(file, &serde_json::to_vec(self)?)
    }

    pub fn choose_folder(&mut self, folder: &Path) -> io::Result<()> {
        let (key, checkout) = self.select_checkout(folder)?;
        self.added.entry(key).or_default().insert(checkout);
        Ok(())
    }

    pub fn add_destination(&mut self, folder: &Path) -> io::Result<()> {
        let (key, checkout) =
            identify(folder).ok_or_else(|| io::Error::other("Choose a folder in a Git repository."))?;
        self.added.entry(key).or_default().insert(checkout);
        Ok(())
    }

    pub fn pick_checkout(&mut self, folder: &Path) -> io::Result<()> {
        self.select_checkout(folder).map(|_| ())
    }

    fn select_checkout(&mut self, folder: &Path) -> io::Result<(String, PathBuf)> {
        let (key, checkout) =
            identify(folder).ok_or_else(|| io::Error::other("Choose a folder in a Git repository."))?;
        if let Filter::Repository(current) = &self.filter
            && current != &key
        {
            return Err(io::Error::other("Choose a checkout of the selected repository."));
        }
        self.filter = Filter::Repository(key.clone());
        self.remembered.insert(key.clone(), checkout.clone());
        Ok((key, checkout))
    }

    pub fn known(&self, project_folders: Vec<PathBuf>) -> Checkouts {
        let mut checkouts = Checkouts::default();
        // Sidebar projects supply the default when the person has not picked a clone.
        for folder in project_folders {
            if let Some((key, checkout)) = identify(&folder) {
                checkouts.add(key, checkout);
            }
        }
        for (key, folders) in &self.added {
            for folder in folders {
                checkouts.add_if_same_repository(key, folder);
            }
        }
        for (key, folder) in &self.remembered {
            checkouts.add_if_same_repository(key, folder);
        }
        if let Filter::Repository(key) = &self.filter
            && let Some(folder) = key.strip_prefix("git:").and_then(|git| Path::new(git).parent())
        {
            checkouts.add_if_same_repository(key, folder);
        }
        checkouts
    }
}

#[derive(Default)]
pub(super) struct Checkouts(BTreeMap<String, Vec<PathBuf>>);

impl Checkouts {
    fn add(&mut self, key: String, checkout: PathBuf) {
        let clones = self.0.entry(key).or_default();
        if !clones.contains(&checkout) {
            clones.push(checkout);
        }
    }

    fn add_if_same_repository(&mut self, key: &str, folder: &Path) {
        if let Some((found, checkout)) = identify(folder)
            && found == key
        {
            self.add(found, checkout);
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn for_repo(&self, key: &str) -> &[PathBuf] {
        self.0.get(key).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn exchange_checkout<'a>(&'a self, selection: &Selection) -> Option<&'a Path> {
        let Filter::Repository(key) = &selection.filter else {
            return None;
        };
        let clones = self.for_repo(key);
        selection
            .remembered
            .get(key)
            .and_then(|remembered| clones.iter().find(|checkout| *checkout == remembered))
            .or_else(|| clones.first())
            .map(PathBuf::as_path)
    }
}

fn identify(folder: &Path) -> Option<(String, PathBuf)> {
    let checkout = Repository::primary_checkout(folder)?;
    let Scope::Repository(key) = Repository::discover(&checkout)?.scope() else {
        return None;
    };
    Some((key, checkout))
}

pub(super) fn local_project_folders() -> Vec<PathBuf> {
    #[cfg(not(any(test, feature = "test-support")))]
    if let Ok(Some(store)) = crate::local_store::open()
        && let Ok(mut projects) = store.projects()
    {
        projects.sort_by_key(|project| project.archived);
        return projects
            .into_iter()
            .map(|project| PathBuf::from(project.path))
            .collect();
    }
    Vec::new()
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
