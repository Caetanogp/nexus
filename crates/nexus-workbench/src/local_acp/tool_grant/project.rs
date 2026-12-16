use std::{
    io,
    path::{Path, PathBuf},
};

use nexus_agent_memory::{Repository, Sharing};

use crate::local_acp::{CwdIdentity, cwd::PinnedDirectory};
use crate::{Result, Store};

mod repository;
use repository::{GitIdentity, GitLookupError};

pub(super) type Registrations = Vec<(String, PathBuf)>;

#[derive(PartialEq, Eq)]
pub(super) enum ProjectCheck {
    Current,
    Changed,
    Unsupported(&'static str),
    Unavailable,
}

#[derive(Clone, Copy)]
pub(super) enum BindingScope {
    Folder,
    Repository,
}

pub(in crate::local_acp) struct ProjectBinding {
    id: String,
    registered_root: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) cwd_pin: PinnedDirectory,
    root: PathBuf,
    cwd_identity: CwdIdentity,
    root_pin: PinnedDirectory,
    repository: Option<GitIdentity>,
    checkout: Option<GitIdentity>,
    memory_policy: Option<(Sharing, Option<i64>)>,
    scope: BindingScope,
}

impl ProjectBinding {
    pub(super) fn bind(
        paths: &Registrations,
        id: &str,
        cwd: &Path,
        memory_policy: Option<(Sharing, Option<i64>)>,
        scope: BindingScope,
    ) -> Result<Self> {
        let canonical = cwd
            .canonicalize()
            .map_err(|_| "The local ACP project folder cannot be read.")?;
        let cwd_pin = PinnedDirectory::open(&canonical).map_err(|_| "The local ACP project folder is unavailable.")?;
        let cwd_identity = cwd_pin
            .identity()
            .map_err(|_| "The local ACP project folder is unavailable.")?;
        let checkout =
            GitIdentity::capture(&canonical, &cwd_pin, scope).map_err(|error| LookupError::from(error).message())?;
        let project =
            unique_project(paths, &canonical, &cwd_pin, checkout.as_ref(), scope).map_err(LookupError::message)?;
        if cwd != canonical
            && !cwd
                .strip_prefix(project.registered_root)
                .is_ok_and(|suffix| project.root.join(suffix) == canonical)
        {
            return Err("Choose the registered project or worktree without a symlink or path escape.".into());
        }
        if project.id != id {
            return Err("The local ACP folder belongs to a different registered Desktop project.".into());
        }
        Ok(Self {
            id: id.into(),
            registered_root: project.registered_root.clone(),
            cwd: canonical,
            cwd_pin,
            root: project.root,
            cwd_identity,
            root_pin: project.directory,
            repository: project.repository,
            checkout,
            memory_policy,
            scope,
        })
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn repository(&self) -> Option<Repository> {
        self.repository.as_ref().map(|git| git.repository.clone())
    }

    pub(super) fn current(&self, store: &Store) -> Result<bool> {
        match self.memory_policy {
            Some(policy) => Ok(store.memory_sharing_generation(&self.id)? == policy),
            None => Ok(true),
        }
    }

    pub(super) fn matches_paths(&self, paths: &Registrations) -> ProjectCheck {
        match self.match_binding(paths) {
            Ok(true) => ProjectCheck::Current,
            Err(LookupError::Unavailable) => ProjectCheck::Unavailable,
            Err(LookupError::Unsupported(reason)) => ProjectCheck::Unsupported(reason),
            Ok(false) | Err(LookupError::Missing | LookupError::Ambiguous | LookupError::DifferentRepository) => {
                ProjectCheck::Changed
            }
        }
    }

    fn match_binding(&self, paths: &Registrations) -> std::result::Result<bool, LookupError> {
        let Some(cwd) = registered_folder(&self.cwd)? else {
            return Ok(false);
        };
        if cwd != self.cwd || PinnedDirectory::open(&cwd)?.identity()? != self.cwd_identity {
            return Ok(false);
        }
        let checkout = GitIdentity::capture(&cwd, &self.cwd_pin, self.scope)?;
        if checkout != self.checkout {
            return Ok(false);
        }
        let project = unique_project(paths, &cwd, &self.cwd_pin, checkout.as_ref(), self.scope)?;
        Ok(project.id == self.id
            && project.registered_root == &self.registered_root
            && project.root == self.root
            && project.directory.identity()? == self.root_pin.identity()?
            && project.repository == self.repository)
    }
}

enum LookupError {
    Missing,
    Ambiguous,
    DifferentRepository,
    Unsupported(&'static str),
    Unavailable,
}

impl LookupError {
    fn message(self) -> &'static str {
        match self {
            Self::Missing => "The local ACP folder is outside registered Desktop projects.",
            Self::Ambiguous => "The local ACP folder matches more than one registered Desktop project.",
            Self::DifferentRepository => {
                "The local ACP folder is in a different Git checkout from its registered project."
            }
            Self::Unsupported(reason) => reason,
            Self::Unavailable => "Nexus could not check a registered Desktop project. Try again.",
        }
    }
}

impl From<io::Error> for LookupError {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

impl From<GitLookupError> for LookupError {
    fn from(error: GitLookupError) -> Self {
        match error {
            GitLookupError::Unavailable => Self::Unavailable,
            GitLookupError::Unsupported(reason) => Self::Unsupported(reason),
        }
    }
}

struct ProjectMatch<'a> {
    id: &'a str,
    registered_root: &'a PathBuf,
    root: PathBuf,
    directory: PinnedDirectory,
    repository: Option<GitIdentity>,
}

fn unique_project<'a>(
    paths: &'a Registrations,
    cwd: &Path,
    cwd_pin: &PinnedDirectory,
    checkout: Option<&GitIdentity>,
    scope: BindingScope,
) -> std::result::Result<ProjectMatch<'a>, LookupError> {
    let linked = checkout.filter(|repo| repo.linked());
    let mut matched = None;
    for (id, registered_root) in paths {
        let Some(root) = registered_folder(registered_root)? else {
            continue;
        };
        let inside = cwd.starts_with(&root);
        if !inside && linked.is_none() {
            continue;
        }
        let directory = if let Ok(suffix) = cwd.strip_prefix(&root) {
            let mut path = cwd_pin.proc_path();
            path.extend(suffix.components().map(|_| ".."));
            PinnedDirectory::open(&path.join("."))?
        } else {
            PinnedDirectory::open(&root)?
        };
        if !inside {
            if !directory_has_dot_git(&directory)? {
                continue;
            }
            let candidate = GitIdentity::capture(&root, &directory, BindingScope::Folder)?;
            if !linked
                .zip(candidate.as_ref())
                .is_some_and(|(worktree, candidate)| worktree.same_common_directory(candidate))
            {
                continue;
            }
        }
        let repository = GitIdentity::capture(&root, &directory, scope)?;
        let owns_worktree = linked
            .zip(repository.as_ref())
            .is_some_and(|(worktree, candidate)| worktree.same_repository(candidate));
        if inside || owns_worktree {
            if matched.is_some() {
                return Err(LookupError::Ambiguous);
            }
            matched = Some(ProjectMatch {
                id,
                registered_root,
                root,
                directory,
                repository,
            });
        }
    }
    let project = matched.ok_or(LookupError::Missing)?;
    if matches!(scope, BindingScope::Folder) {
        return Ok(project);
    }
    match (checkout, project.repository.as_ref()) {
        (None, None) => Ok(project),
        (Some(checkout), Some(repository)) if checkout.same_repository(repository) => Ok(project),
        _ => Err(LookupError::DifferentRepository),
    }
}

fn registered_folder(path: &Path) -> io::Result<Option<PathBuf>> {
    match path.canonicalize() {
        Ok(canonical) => Ok(Some(canonical)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match path.symlink_metadata() {
            Err(missing)
                if missing.kind() == io::ErrorKind::NotFound
                    && path.parent().is_some_and(|parent| parent.canonicalize().is_ok()) =>
            {
                Ok(None)
            }
            _ => Err(error),
        },
        Err(error) => Err(error),
    }
}

fn directory_has_dot_git(directory: &PinnedDirectory) -> io::Result<bool> {
    match directory.proc_path().join(".git").symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn origin(root: &Path, project: &str) {
        fs::create_dir_all(root.join(".git")).expect("create fixture Git metadata");
        fs::write(
            root.join(".git/config"),
            format!("[remote \"origin\"]\n\turl = https://example.invalid/test/{project}.git\n"),
        )
        .expect("write local Git metadata");
    }

    #[test]
    fn verified_repository_comes_from_open_root_and_cannot_follow_replacement() {
        let tmp = tempfile::tempdir().expect("create fixture");
        let root = tmp.path().canonicalize().expect("fixture root").join("checkout");
        origin(&root, "a");
        let paths = vec![("approved".into(), root.clone())];
        let binding = ProjectBinding::bind(
            &paths,
            "approved",
            &root,
            Some((Sharing::Shared, None)),
            BindingScope::Repository,
        )
        .expect("bind project A");
        let repo_a = binding.repository().expect("verified A memory identity");
        assert!(repo_a.key().ends_with("/a"));
        origin(&root, "b");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
        assert_eq!(binding.repository(), Some(repo_a));

        origin(&root, "a");
        fs::rename(&root, root.with_file_name("old")).expect("move the verified directory");
        origin(&root, "b");
        assert!(GitIdentity::capture(&root, &binding.cwd_pin, BindingScope::Repository).is_err());
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
    }

    #[test]
    fn repository_binding_tracks_an_origin_after_the_display_limit() {
        let fixture = tempfile::tempdir().expect("create fixture");
        let root = fixture.path().canonicalize().expect("fixture root");
        let config = root.join(".git/config");
        fs::create_dir(root.join(".git")).expect("create fixture Git directory");
        let mut remotes = String::new();
        for index in 0..17 {
            remotes.push_str(&format!(
                "[remote \"fixture-{index}\"]\nurl = https://example.invalid/other/{index}\n"
            ));
        }
        let write_origin = |name| {
            fs::write(
                &config,
                format!("{remotes}[remote \"origin\"]\nurl = https://example.invalid/checkout/{name}\n"),
            )
            .expect("change fixture origin");
        };
        write_origin("one");
        let paths = vec![("approved".into(), root.clone())];
        let binding = ProjectBinding::bind(
            &paths,
            "approved",
            &root,
            Some((Sharing::Shared, None)),
            BindingScope::Repository,
        )
        .expect("bind repository with a late origin");
        assert!(
            binding
                .repository()
                .expect("bound repository")
                .key()
                .ends_with("/checkout/one")
        );
        write_origin("two");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
    }

    #[test]
    fn project_grants_refuse_ambiguous_git_config() {
        let fixture = tempfile::tempdir().expect("create fixture");
        let root = fixture.path().canonicalize().expect("fixture root");
        fs::create_dir(root.join(".git")).expect("create fixture Git directory");
        let paths = vec![("approved".into(), root.clone())];
        let bind = |scope| ProjectBinding::bind(&paths, "approved", &root, Some((Sharing::Shared, None)), scope);
        for config in [
            "[remote \"origin\"]\nurl = https://example.invalid/one\nurl = https://example.invalid/two\n",
            "[remote \"origin\"]\nurl =\n",
            "[includeIf \"gitdir:/example/\"]\npath = another.conf\n",
            "[url \"https://example.invalid/one\"]\ninsteadOf = old:\n",
            "[extensions]\nworktreeConfig = true\nworktreeConfig = false\n",
            "[remote \"origin\"]\nurl = \"invalid\n",
        ] {
            fs::write(root.join(".git/config"), config).expect("write fixture Git config");
            assert!(bind(BindingScope::Repository).is_err(), "{config}");
            assert!(bind(BindingScope::Folder).is_ok(), "{config}");
        }
    }

    #[test]
    fn sparse_linked_checkout_accepts_local_settings_and_refuses_an_origin_override() {
        let fixture = tempfile::tempdir().expect("create fixture");
        let root = fixture.path().canonicalize().expect("fixture root");
        let checkout = root.join("checkout");
        let worktree = root.join("linked");
        fs::create_dir(&checkout).expect("create checkout");
        let git = |cwd: &Path, args: &[&str]| {
            let mut options = vec![
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Offline",
                "-c",
                "user.email=offline@example.invalid",
            ];
            options.extend_from_slice(args);
            crate::git::git(cwd, &options).expect("local Git fixture")
        };
        git(&checkout, &["init", "--template="]);
        fs::create_dir(checkout.join("src")).expect("create tracked folder");
        fs::write(checkout.join("src/readme"), "fixture").expect("create tracked file");
        git(&checkout, &["add", "src/readme"]);
        git(&checkout, &["commit", "-m", "fixture"]);
        git(
            &checkout,
            &[
                "config",
                "--local",
                "remote.origin.url",
                "https://example.invalid/project.git",
            ],
        );
        git(
            &checkout,
            &[
                "worktree",
                "add",
                "--detach",
                worktree.to_str().expect("fixture worktree path"),
            ],
        );
        git(&worktree, &["sparse-checkout", "set", "--cone", "src"]);

        let paths = vec![("approved".into(), checkout.clone())];
        let bind = |cwd, scope| ProjectBinding::bind(&paths, "approved", cwd, Some((Sharing::Shared, None)), scope);
        let linked = bind(&worktree, BindingScope::Repository).expect("bind safe sparse checkout");
        assert_eq!(linked.repository(), Repository::discover(&worktree));
        assert!(linked.matches_paths(&paths) == ProjectCheck::Current);
        git(
            &worktree,
            &[
                "config",
                "--worktree",
                "remote.origin.url",
                "https://example.invalid/other.git",
            ],
        );

        let ProjectCheck::Unsupported(reason) = linked.matches_paths(&paths) else {
            panic!("an identity override must be refused");
        };
        assert!(reason.contains("remove identity overrides"));
        assert!(
            bind(&worktree, BindingScope::Repository)
                .err()
                .expect("refuse launch")
                .contains(reason)
        );
        assert!(bind(&worktree, BindingScope::Folder).is_ok());
        assert!(bind(&checkout, BindingScope::Repository).is_ok());
    }

    #[test]
    fn a_nested_checkout_cannot_use_the_outer_projects_git_identity() {
        let tmp = tempfile::tempdir().expect("create fixture");
        let root = tmp.path().canonicalize().expect("fixture root").join("checkout");
        let nested = root.join("nested");
        origin(&root, "outer");
        fs::create_dir(&nested).expect("create project subfolder");
        let paths = vec![("approved".into(), root.clone())];
        let bind = || {
            ProjectBinding::bind(
                &paths,
                "approved",
                &nested,
                Some((Sharing::Shared, None)),
                BindingScope::Repository,
            )
        };
        let binding = bind().expect("bind subfolder in the approved checkout");

        origin(&nested, "nested");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
        assert!(bind().is_err());
    }

    #[test]
    fn separate_git_metadata_shares_the_builtin_relative_origin_key_with_its_linked_worktree() {
        let fixture = tempfile::tempdir().expect("create fixture");
        let root = fixture.path().canonicalize().expect("fixture root");
        let checkout = root.join("src/app");
        let metadata = root.join("metadata/.git");
        let linked = root.join("linked");
        let upstream = root.join("upstream");
        for dir in [
            &checkout,
            metadata.parent().expect("metadata parent"),
            &upstream,
            &root.join("src/upstream"),
        ] {
            fs::create_dir_all(dir).expect("create fixture directory");
        }
        let git = |args: &[&str]| {
            let mut options = vec![
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Offline",
                "-c",
                "user.email=offline@example.invalid",
            ];
            options.extend_from_slice(args);
            crate::git::git(&checkout, &options).expect("local Git fixture")
        };
        git(&[
            "init",
            "--template=",
            "--separate-git-dir",
            metadata.to_str().expect("UTF-8 metadata path"),
        ]);
        git(&["config", "--local", "remote.origin.url", "../upstream"]);
        git(&["commit", "--allow-empty", "-m", "fixture"]);
        git(&[
            "worktree",
            "add",
            "--detach",
            linked.to_str().expect("UTF-8 worktree path"),
        ]);

        let paths = vec![("approved".into(), checkout.clone())];
        let expected_key = format!("file:{}", upstream.display());
        for cwd in [&checkout, &linked] {
            let builtin = Repository::discover(cwd).expect("built-in memory identity");
            assert_eq!(builtin.key(), expected_key);
            let grant = ProjectBinding::bind(
                &paths,
                "approved",
                cwd,
                Some((Sharing::Shared, None)),
                BindingScope::Repository,
            )
            .expect("bind the registered checkout or its verified worktree");
            assert_eq!(grant.repository(), Some(builtin));
            assert!(grant.matches_paths(&paths) == ProjectCheck::Current);
        }
    }

    #[test]
    fn linked_checkout_tracks_its_own_metadata_as_well_as_the_common_repository() {
        let tmp = tempfile::tempdir().expect("create fixture");
        let parent = tmp.path().canonicalize().expect("fixture root");
        let primary = parent.join("primary");
        let linked = parent.join("linked");
        origin(&primary, "shared");
        let control = primary.join(".git/worktrees/linked");
        fs::create_dir_all(&control).expect("create linked control directory");
        fs::create_dir(&linked).expect("create linked checkout");
        let dot_git = linked.join(".git");
        let pointer = format!("gitdir: {}\n", control.display());
        fs::write(&dot_git, &pointer).expect("link to common repository");
        fs::write(control.join("gitdir"), dot_git.to_str().expect("UTF-8 fixture")).expect("write reciprocal link");
        fs::write(control.join("commondir"), "../..\n").expect("write common directory");

        let paths = vec![("approved".into(), primary)];
        let binding = ProjectBinding::bind(
            &paths,
            "approved",
            &linked,
            Some((Sharing::Shared, None)),
            BindingScope::Repository,
        )
        .expect("verify linked checkout");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Current);
        fs::remove_file(control.join("commondir")).expect("temporarily remove the linked common directory pointer");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Unavailable);
        fs::write(control.join("commondir"), "../..\n").expect("restore the common directory pointer");
        fs::write(
            control.join("gitdir"),
            parent.join("unknown/.git").to_str().expect("UTF-8 fixture"),
        )
        .expect("point metadata at a missing checkout");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Unavailable);
        fs::write(control.join("gitdir"), dot_git.to_str().expect("UTF-8 fixture")).expect("restore reciprocal link");

        fs::rename(&dot_git, linked.join("old.git")).expect("retain the original .git file");
        fs::write(dot_git, pointer).expect("replace the .git file with identical text");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
    }

    #[test]
    fn unresolved_alias_withholds_grant_until_it_can_be_checked() {
        let tmp = tempfile::tempdir().expect("create fixture");
        let parent = tmp.path().canonicalize().expect("fixture root");
        let root = parent.join("project");
        let missing = parent.join("unmounted");
        let alias = parent.join("alias");
        fs::create_dir(&root).expect("create fixture project");
        fs::create_dir(&missing).expect("create unrelated fixture directory");
        symlink(&missing, &alias).expect("register unrelated symlink");
        let paths = vec![("approved".into(), root.clone()), ("other".into(), alias.clone())];
        let binding = ProjectBinding::bind(
            &paths,
            "approved",
            &root,
            Some((Sharing::Shared, None)),
            BindingScope::Repository,
        )
        .expect("bind unique project");
        fs::remove_dir(&missing).expect("temporarily break the alias");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Unavailable);
        fs::create_dir(&missing).expect("restore the unrelated target");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Current);
        fs::remove_file(&alias).expect("replace the unrelated alias");
        symlink(&root, &alias).expect("alias the approved project");
        assert!(binding.matches_paths(&paths) == ProjectCheck::Changed);
    }
}
