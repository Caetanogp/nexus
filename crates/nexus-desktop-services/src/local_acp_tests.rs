#[test]
fn the_registry_stays_closed_on_every_sandbox_plan() {
    use nexus_desktop_core::agent_sandbox::{Os, plan, without_escaping_open};
    use std::path::Path;

    let home = crate::paths::test_root().join("home");
    let registry = crate::paths::local_acp_dir(&home);
    for os in [Os::Linux, Os::Mac, Os::Windows] {
        let plan = plan(os, &home, &|_| None, None, false, None, Some(1000));
        assert!(plan.closed.iter().any(|dir| registry.starts_with(dir)), "{os:?}");
        assert!(
            plan.open
                .iter()
                .all(|dir| !registry.starts_with(dir) && !dir.starts_with(&registry)),
            "{os:?}"
        );
        for reopened in &plan.open {
            let resolve = |path: &Path| (path == reopened).then(|| registry.clone());
            let (filtered, dropped) = without_escaping_open(&plan, &resolve);
            assert!(dropped.contains(reopened), "{os:?}: {}", reopened.display());
            assert!(!filtered.open.contains(reopened));
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod storage {
    use super::super::{current_installation, existing_profile_database, installation, profile_database, storage::*};
    use crate::paths::local_acp_dir;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::{Path, PathBuf},
    };

    struct Store {
        home: tempfile::TempDir,
        data: PathBuf,
    }

    impl Store {
        fn new() -> Self {
            let home = tempfile::tempdir().expect("home");
            prepare_test_nexus(home.path());
            let data = home.path().join("data");
            fs::create_dir(&data).expect("data directory");
            Self { home, data }
        }

        fn home(&self) -> &Path {
            self.home.path()
        }

        fn open_installation(&self, create: bool) -> PathBuf {
            installation_directory(self.home(), &self.data, create).expect("open installation directory")
        }
    }

    fn prepare_test_nexus(home: &Path) {
        use std::os::unix::fs::DirBuilderExt;

        fs::DirBuilder::new()
            .mode(0o700)
            .create(home.join(".nexus"))
            .expect("create the sandbox parent");
    }

    #[test]
    fn installation_checks_directory_privacy_before_reading_the_saved_id() {
        let store = Store::new();
        let dir = store.open_installation(true);
        let id = installation_in(&dir).expect("save identity");
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(installation_in(&store.open_installation(false)).unwrap(), id);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("make the directory permissive");
        assert!(installation_directory(store.home(), &store.data, false).is_err());
        assert_eq!(fs::read_to_string(dir.join("installation")).unwrap(), id.to_string());
    }

    #[test]
    fn installation_refuses_links_and_non_regular_identity_files() {
        let store = Store::new();
        let dir = store.open_installation(true);
        let path = dir.join("installation");
        let target = store.home().join("external");
        symlink(&target, &path).expect("dangling link");
        assert!(installation_in(&dir).is_err());
        assert!(!target.exists());
        fs::write(&target, uuid::Uuid::new_v4().to_string()).expect("external ID");
        assert!(installation_in(&dir).is_err());
        fs::remove_file(&path).expect("remove fixture link");
        fs::create_dir(&path).expect("non-regular ID");
        assert!(installation_in(&dir).is_err());
    }

    #[test]
    fn installation_refuses_a_hard_linked_identity_file() {
        let store = Store::new();
        let dir = store.open_installation(true);
        let id = installation_in(&dir).expect("save identity");
        let link = store.home().join("external");
        fs::hard_link(dir.join("installation"), &link).expect("link identity outside the registry");
        assert!(installation_in(&dir).is_err());

        fs::remove_file(link).expect("remove the fixture link");
        assert_eq!(installation_in(&dir).expect("read the original identity"), id);
    }

    #[test]
    fn concurrent_installations_share_the_persisted_identity() {
        let store = Store::new();
        let barrier = std::sync::Barrier::new(2);
        let open = || {
            barrier.wait();
            installation_in(&store.open_installation(true)).expect("open installation")
        };
        let (first, second) = std::thread::scope(|scope| {
            let other = scope.spawn(open);
            (open(), other.join().expect("join installer"))
        });
        assert_eq!(first, second);
        assert_eq!(installation_in(&store.open_installation(false)).unwrap(), first);
    }

    #[test]
    fn registry_creation_makes_private_directories() {
        use nexus_workbench::acp_profile::{LocalScope, Profiles};
        use uuid::Uuid;

        let home = tempfile::tempdir().expect("home");
        let dir = local_acp_dir(home.path());
        assert!(profile_database_path(home.path(), false).is_err());
        assert!(!dir.parent().unwrap().exists());

        let path = profile_database_path(home.path(), true).expect("create registry");
        let owner = LocalScope {
            installation: Uuid::new_v4(),
            user: Uuid::new_v4(),
        };
        Profiles::open(&path, "test", owner, |_, _| Default::default()).expect("open the registry with SQLite");
        assert_eq!(profile_database_path(home.path(), false).expect("read registry"), path);
        for folder in [&dir, dir.parent().unwrap()] {
            assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }

    #[test]
    fn registry_open_refuses_symlinked_directories() {
        let home = tempfile::tempdir().expect("home");
        let outside = tempfile::tempdir().expect("outside home");
        fs::set_permissions(outside.path(), fs::Permissions::from_mode(0o700)).expect("private target");
        let dir = local_acp_dir(home.path());
        let nexus = dir.parent().unwrap();
        symlink(outside.path(), nexus).expect("link .nexus");
        assert!(profile_database_path(home.path(), true).is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

        fs::remove_file(nexus).expect("remove fixture link");
        fs::create_dir(nexus).expect("create .nexus");
        fs::set_permissions(nexus, fs::Permissions::from_mode(0o755)).expect("allow traversing .nexus");
        symlink(outside.path(), &dir).expect("link local-acp");
        assert!(profile_database_path(home.path(), true).is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

        fs::remove_file(&dir).expect("remove fixture link");
        profile_database_path(home.path(), true).expect("create the registry under an existing .nexus");
    }

    #[test]
    fn registry_open_refuses_symlinked_sqlite_files() {
        let home = tempfile::tempdir().expect("home");
        prepare_test_nexus(home.path());
        let path = profile_database_path(home.path(), true).expect("private registry");
        let outside = home.path().join("outside");
        fs::remove_file(&path).expect("remove the fixture database");
        symlink(&outside, &path).expect("redirect registry");
        assert!(profile_database_path(home.path(), true).is_err());
        assert!(!outside.exists());

        fs::remove_file(&path).expect("remove fixture link");
        profile_database_path(home.path(), true).expect("create registry");
        symlink(&outside, path.with_file_name("profiles.sqlite3-journal")).expect("redirect rollback journal");
        assert!(profile_database_path(home.path(), false).is_err());
    }

    #[test]
    fn registry_open_refuses_a_public_registry_directory() {
        let home = tempfile::tempdir().expect("home");
        prepare_test_nexus(home.path());
        let path = profile_database_path(home.path(), true).expect("private registry");
        let registry = path.parent().expect("registry directory");
        fs::set_permissions(registry, fs::Permissions::from_mode(0o755)).expect("make the registry public");
        assert!(profile_database_path(home.path(), false).is_err());
    }

    #[cfg(target_os = "macos")]
    fn change_acl(path: &Path, action: &str, entry: &str) {
        let output = nexus_workbench::process::command("/bin/chmod")
            .args([action, entry])
            .arg(path)
            .output()
            .expect("change an extended ACL");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registry_open_refuses_extended_acls_on_private_directories() {
        for relative in [".nexus", ".nexus/local-acp"] {
            let home = tempfile::tempdir().expect("home");
            profile_database_path(home.path(), true).expect("private registry");
            let directory = home.path().join(relative);
            change_acl(&directory, "+a", "everyone allow list");
            assert_eq!(fs::metadata(directory).unwrap().permissions().mode() & 0o777, 0o700);
            assert!(profile_database_path(home.path(), false).is_err(), "{relative}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registry_open_refuses_a_write_acl_on_an_ancestor() {
        let parent = tempfile::tempdir().expect("home parent");
        let home = parent.path().join("home");
        fs::create_dir(&home).expect("home");
        change_acl(parent.path(), "+a", "everyone allow add_file");
        assert!(profile_database_path(&home, true).is_err());
        assert!(!home.join(".nexus").exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registry_open_accepts_the_standard_deny_acl_on_the_home() {
        let home = tempfile::tempdir().expect("home");
        let entry = "group:everyone deny delete";
        change_acl(home.path(), "+a", entry);
        let result = profile_database_path(home.path(), true);
        change_acl(home.path(), "-a", entry);
        result.expect("open registry with a deny-only home ACL");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registry_open_refuses_an_extended_acl_on_a_database_file() {
        let home = tempfile::tempdir().expect("home");
        let path = profile_database_path(home.path(), true).expect("private registry");
        change_acl(&path, "+a", "everyone allow read");
        assert!(profile_database_path(home.path(), false).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn installation_refuses_an_extended_acl_on_the_identity_file() {
        let store = Store::new();
        let dir = store.open_installation(true);
        installation_in(&dir).expect("private installation");
        change_acl(&dir.join("installation"), "+a", "everyone allow read");
        assert!(installation_in(&dir).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn registry_open_refuses_symlinked_sandbox_exceptions() {
        for name in ["pages", "bin", "lib"] {
            let home = tempfile::tempdir().expect("home");
            prepare_test_nexus(home.path());
            profile_database_path(home.path(), true).expect("private registry");
            let link = home.path().join(".nexus").join(name);
            symlink("local-acp", &link).expect("link a sandbox exception to the registry");
            assert!(profile_database_path(home.path(), false).is_err(), "{name}");
        }
    }

    #[test]
    fn data_stores_keep_separate_identities_in_one_registry() {
        let home = crate::paths::test_root().join("home");
        fs::create_dir_all(&home).expect("test home");
        prepare_test_nexus(&home);
        let stores = tempfile::tempdir_in(&home).expect("data store parent");
        let first = stores.path().join("first");
        let second = stores.path().join("second");
        let alias = stores.path().join("first-alias");
        fs::create_dir(&first).expect("first data store");
        fs::create_dir(&second).expect("second data store");
        symlink(&first, &alias).expect("alias for the first data store");

        let first_id = installation(&first).expect("first identity");
        let db = profile_database().expect("create the shared database");
        let second_id = installation(&second).expect("second identity");
        assert_ne!(first_id, second_id);
        assert!(installation(&alias).is_err());
        assert!(current_installation(&alias).is_err());
        assert_eq!(current_installation(&second).expect("second identity"), second_id);
        assert_eq!(existing_profile_database().expect("shared database"), db);

        let ancestor = stores.path().join("store-alias");
        symlink(stores.path(), &ancestor).expect("alias for the parent of both stores");
        assert!(installation(&ancestor.join("first")).is_err());
        assert!(current_installation(&ancestor.join("second")).is_err());

        for data in [first, second] {
            let dir = installation_directory(&home, &data, false).expect("installation directory");
            let installation = dir.canonicalize().expect("installation path");
            assert_eq!(installation.parent(), db.parent());
            assert!(!data.join("local-acp").exists());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn installation_refuses_a_case_alias_for_the_data_folder() {
        let store = Store::new();
        store.open_installation(true);
        let alias = store.home().join("DATA");
        assert!(installation_directory(store.home(), &alias, true).is_err());
        assert!(installation_directory(store.home(), &alias, false).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn installation_refuses_a_data_volume_alias() {
        let store = Store::new();
        store.open_installation(true);
        let canonical = store.data.canonicalize().expect("canonical data directory");
        let alias = Path::new("/System/Volumes/Data").join(canonical.strip_prefix("/").unwrap());
        assert!(alias.is_dir(), "fixture must exist under both spellings");
        assert!(installation_directory(store.home(), &alias, true).is_err());
    }

    #[test]
    fn a_linked_home_uses_the_same_registry_and_installation() {
        let store = Store::new();
        let parent = tempfile::tempdir().expect("parent of home alias");
        let home = parent.path().join("home");
        symlink(store.home(), &home).expect("link to home");
        let original = installation_in(&store.open_installation(true)).expect("original installation");
        let linked = installation_directory(&home, &home.join("data"), false).expect("linked home installation");
        assert_eq!(installation_in(&linked).expect("read that same installation"), original);
        assert_eq!(
            profile_database_path(&home, true).expect("create database through linked home"),
            profile_database_path(store.home(), false).expect("same database through real home")
        );
    }
}
