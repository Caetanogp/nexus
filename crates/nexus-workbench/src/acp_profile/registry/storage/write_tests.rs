use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

struct Fixture {
    dir: tempfile::TempDir,
    owner: LocalScope,
    id: ProfileId,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: crate::acp_profile::test_registry_directory().expect("registry fixture"),
            owner: LocalScope {
                installation: Uuid::new_v4(),
                user: Uuid::new_v4(),
            },
            id: ProfileId::generate(),
        }
    }

    fn db(&self) -> std::path::PathBuf {
        self.dir.path().join("profiles.sqlite3")
    }

    fn open(&self) -> Profiles {
        Profiles::open(&self.db(), "offline|personal", self.owner, |_, _| BTreeMap::new()).expect("open registry")
    }

    fn approval(&self, profiles: &mut Profiles) -> Uuid {
        let review = profiles.review(self.id, self.owner).expect("review profile");
        profiles.approve(self.id, self.owner, review).expect("approve profile");
        profiles.resolve(self.id, self.owner).expect("read approval").revision()
    }
}

fn local(name: &str, command: &Path) -> LocalProfile {
    let profile = Profile::parse(
        &serde_json::json!({
            "version": 1, "name": name, "protocol": "acp", "command": command,
        })
        .to_string(),
    )
    .expect("parse portable fixture");
    LocalProfile::new(profile, BTreeMap::new()).expect("prepare local fixture")
}

struct WriteFailure(Connection);

impl WriteFailure {
    fn start(fixture: &Fixture) -> Self {
        let db = Connection::open(fixture.db()).expect("open fixture database for failure injection");
        db.execute_batch(
            "create trigger fail_approval_write before update on acp_approvals
            begin select raise(abort,'fixture storage failure'); end;",
        )
        .expect("reject approval writes");
        Self(db)
    }

    fn stop(self) {
        self.0
            .execute_batch("drop trigger fail_approval_write")
            .expect("restore approval writes");
    }
}

#[test]
fn reject_profile_expansion_before_saving_and_reopen_its_neighbors() {
    let f = Fixture::new();
    let mut db = f.open();
    let portable = |suffix: &str| {
        let empty = format!(
            r#"{{"version":1,"name":"Boundary","protocol":"acp","command":"/usr/bin/true","args":[""]{suffix}}}"#
        );
        let data = "x".repeat(64 * 1024 - empty.len());
        let json = empty.replace(r#"args":[""]"#, &format!(r#"args":["{data}"]"#));
        assert_eq!(json.len(), 64 * 1024);
        LocalProfile::new(Profile::parse(&json).expect("parse boundary input"), BTreeMap::new())
            .expect("determine the local declaration")
    };
    db.insert(f.id, f.owner, local("Healthy", Path::new("/usr/bin/true")))
        .expect("save healthy neighbor");
    let boundary = ProfileId::generate();
    assert!(db.insert(boundary, f.owner, portable("")).is_err());
    assert!(db.edit(f.id, f.owner, portable("")).is_err());
    db.insert(
        boundary,
        f.owner,
        portable(r#","env":[],"nexusTools":{"enabled":false,"groups":[]}"#),
    )
    .expect("save a declaration whose persisted form fits exactly");
    drop(db);
    let reopened = f.open();
    assert_eq!(
        reopened
            .get(f.id, f.owner)
            .expect("healthy row survives")
            .profile()
            .name(),
        "Healthy"
    );
    assert_eq!(
        reopened
            .get(boundary, f.owner)
            .expect("boundary row survives")
            .profile()
            .portable_json()
            .len(),
        64 * 1024
    );
}

#[test]
fn failed_revoke_and_approval_deny_access_and_allow_same_instance_retries() {
    let f = Fixture::new();
    let mut db = f.open();
    db.insert(f.id, f.owner, local("Fixture", Path::new("/usr/bin/true")))
        .expect("save profile");
    let original = f.approval(&mut db);
    let stale = db.review(f.id, f.owner).expect("review before revoke");
    let failure = WriteFailure::start(&f);
    assert!(db.revoke(f.id, f.owner).is_err());
    assert!(db.resolve(f.id, f.owner).is_none());
    failure.stop();
    db.revoke(f.id, f.owner).expect("retry revoke with the saved revision");
    assert!(db.approve(f.id, f.owner, stale).is_err());
    assert!(f.open().resolve(f.id, f.owner).is_none());

    let before_failure = f.approval(&mut db);
    let review = db.review(f.id, f.owner).expect("review before approval");
    let stale = db.review(f.id, f.owner).expect("hold a second review");
    let failure = WriteFailure::start(&f);
    assert!(db.approve(f.id, f.owner, review).is_err());
    assert!(db.resolve(f.id, f.owner).is_none());
    failure.stop();
    assert!(db.approve(f.id, f.owner, stale).is_err());
    let current = f.approval(&mut db);
    assert_ne!(current, original);
    assert_ne!(current, before_failure);
    assert_eq!(
        f.open()
            .resolve(f.id, f.owner)
            .expect("read persisted retry")
            .revision(),
        current
    );
}

#[test]
fn failed_invalidation_stays_denied_and_cannot_overwrite_a_competing_edit() {
    let f = Fixture::new();
    let first = f.dir.path().join("first");
    let second = f.dir.path().join("second");
    let command = f.dir.path().join("fixture");
    for executable in [&first, &second] {
        std::fs::write(executable, "fixture").expect("create fixture file");
        std::fs::set_permissions(executable, std::fs::Permissions::from_mode(0o700)).expect("mark executable");
    }
    let link = |target: &Path| {
        if command.is_symlink() {
            std::fs::remove_file(&command).expect("remove old link");
        }
        symlink(target, &command).expect("select a new target");
    };
    link(&first);
    let mut db = f.open();
    db.insert(f.id, f.owner, local("Fixture", &command))
        .expect("save the symlink declaration");
    let original = f.approval(&mut db);
    let stale = db.review(f.id, f.owner).expect("review before target change");
    let failure = WriteFailure::start(&f);
    link(&second);
    assert!(db.resolve(f.id, f.owner).is_none());
    link(&first);
    assert!(
        db.resolve(f.id, f.owner).is_none(),
        "restoring the target cannot restore access"
    );
    failure.stop();
    assert!(db.approve(f.id, f.owner, stale).is_err());
    let retried = f.approval(&mut db);
    assert_ne!(retried, original);

    let failure = WriteFailure::start(&f);
    link(&second);
    assert!(db.resolve(f.id, f.owner).is_none());
    failure.stop();
    let mut competing = f.open();
    competing
        .edit(f.id, f.owner, local("Replacement", &first))
        .expect("save a competing edit");
    let winner = f.approval(&mut competing);
    assert!(db.revoke(f.id, f.owner).is_err());
    assert!(db.review(f.id, f.owner).is_err());
    assert!(db.resolve(f.id, f.owner).is_none());
    let mut reopened = f.open();
    assert_eq!(
        reopened
            .get(f.id, f.owner)
            .expect("read competing declaration")
            .profile()
            .name(),
        "Replacement"
    );
    assert_eq!(
        reopened
            .resolve(f.id, f.owner)
            .expect("read competing approval")
            .revision(),
        winner
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn an_existing_run_refuses_a_redirected_registry() {
    let fixture = Fixture::new();
    let mut profiles = fixture.open();
    let executable = fixture.dir.path().join("agent");
    std::fs::write(&executable, "fixture").expect("write the fixture program");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))
        .expect("mark the fixture program executable");
    profiles
        .insert(fixture.id, fixture.owner, local("Example", &executable))
        .expect("save a profile");
    fixture.approval(&mut profiles);
    let run = profiles
        .resolve(fixture.id, fixture.owner)
        .expect("resolve the fixture approval")
        .run_approval()
        .expect("read the run approval");
    assert!(run.current().is_some());

    drop(profiles);
    let moved = fixture.dir.path().join("moved.sqlite3");
    std::fs::rename(fixture.db(), &moved).expect("move the fixture database");
    symlink(&moved, fixture.db()).expect("redirect the fixture database");
    assert!(run.current().is_none());
}
