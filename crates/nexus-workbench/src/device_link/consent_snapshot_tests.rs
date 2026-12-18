//! The desktop's consent snapshot: a reader takes only its own account's and computer's version 1, the writer leaves
//! an owner-only file, and the snapshot admits exactly the phones the desktop's store admits.

use std::os::unix::fs::{MetadataExt, PermissionsExt};

use super::*;
use crate::device_link::routing_tests::{identity, workbench};

fn info() -> Info {
    Info {
        available: true,
        computer_id: "c_desk".into(),
        name: "Mac".into(),
        enabled: true,
        scope: None,
        runner_device_id: Some("dev_desk".into()),
        generation: 3,
    }
}

fn snapshot() -> Snapshot {
    Snapshot {
        version: VERSION,
        scope: "gw|org".into(),
        owner: "person-a".into(),
        computer_id: "c_desk".into(),
        generation: 3,
        enabled: true,
        scoped: false,
        granted: Vec::new(),
        revoked: Vec::new(),
        projects: Vec::new(),
    }
}

#[test]
fn a_reader_takes_only_version_1_of_its_account_and_computer() {
    let read = |snapshot: &Snapshot| parse(&serde_json::to_string(snapshot).expect("json"), &identity(), "c_desk");
    assert_eq!(read(&snapshot()), Some(snapshot()));
    let unknown = Snapshot {
        version: 2,
        ..snapshot()
    };
    assert_eq!(read(&unknown), None, "an unknown version");
    let other = Snapshot {
        computer_id: "c_other".into(),
        ..snapshot()
    };
    assert_eq!(read(&other), None, "another computer");
    let other = Snapshot {
        scope: "gw|other".into(),
        ..snapshot()
    };
    assert_eq!(read(&other), None, "another organization");
    let other = Snapshot {
        owner: "person-b".into(),
        ..snapshot()
    };
    assert_eq!(read(&other), None, "another person");
    assert_eq!(parse("{\"version\":1}", &identity(), "c_desk"), None, "half a snapshot");
}

#[test]
fn the_writer_replaces_the_file_whole_and_owner_only() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(FILE);
    std::fs::write(
        &path,
        b"an older snapshot that is longer than the new one will be, by a lot",
    )
    .expect("old");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
    let old = std::fs::metadata(&path).expect("old").ino();

    write(dir.path(), &snapshot()).expect("written");
    let meta = std::fs::metadata(&path).expect("new");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600, "owner-only");
    assert_ne!(meta.ino(), old, "a new file replaced the old one");
    assert_eq!(read(dir.path(), &identity(), "c_desk"), Some(snapshot()));
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .expect("dir")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from(FILE)], "no temporary file is left");
}

/// Each write the snapshot reads wakes the desktop's host at once, so a consent taken back just before the desktop
/// app quits is in the file the service reads.
#[test]
fn each_change_to_the_consent_wakes_the_writer() {
    let wb = workbench();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    wb.store()
        .watch_consent(Some(Box::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })))
        .expect("watched");
    let woke = |what: &str, change: &dyn Fn()| {
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        change();
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) > before,
            "{what} wakes the writer"
        );
    };
    woke("the switch on", &|| {
        wb.store().set_control_enabled(&identity(), true).expect("on")
    });
    woke("a revoke", &|| {
        wb.store().control_revoke(&identity(), "dev_a").expect("revoked");
    });
    woke("a grant", &|| {
        wb.store().control_regrant(&identity(), "dev_a").expect("granted")
    });
    woke("a scope under Gateway's trust", &|| {
        wb.store()
            .set_granted_control(&identity(), DeviceTrust::Gateway, false)
            .expect("off")
    });
    woke("the switch off", &|| {
        wb.store().set_control_enabled(&identity(), false).expect("off")
    });

    wb.store().watch_consent(None).expect("unwatched");
    let before = calls.load(std::sync::atomic::Ordering::SeqCst);
    wb.store().set_control_enabled(&identity(), true).expect("on");
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        before,
        "no longer watched"
    );
}

#[test]
fn the_snapshot_admits_the_phones_the_desktop_admits() {
    let wb = workbench();
    let devices = ["dev_granted", "dev_revoked", "dev_other"];
    let check = |trust: DeviceTrust, what: &str| -> Vec<bool> {
        let snapshot = wb.consent_snapshot(&identity(), trust, &info()).expect("snapshot");
        assert_eq!(snapshot.generation, 3);
        devices
            .iter()
            .map(|device| {
                let stored = wb
                    .store()
                    .control_allows_in(&identity(), trust, device)
                    .expect("allows");
                assert_eq!(snapshot.allows(device), stored, "{what}: {device}");
                stored
            })
            .collect()
    };

    assert_eq!(check(DeviceTrust::Approvals, "off"), [false, false, false]);
    wb.store().set_control_enabled(&identity(), true).expect("on");
    assert_eq!(check(DeviceTrust::Approvals, "on"), [true, true, true]);
    wb.store().control_revoke(&identity(), "dev_revoked").expect("revoked");
    assert_eq!(check(DeviceTrust::Approvals, "revoked"), [true, false, true]);
    wb.store()
        .set_granted_control(&identity(), DeviceTrust::Approvals, true)
        .expect("scoped");
    wb.store().control_regrant(&identity(), "dev_granted").expect("granted");
    assert_eq!(check(DeviceTrust::Approvals, "scoped"), [true, false, false]);
    wb.store()
        .set_granted_control(&identity(), DeviceTrust::Gateway, true)
        .expect("unscoped");
    assert_eq!(check(DeviceTrust::Gateway, "gateway"), [true, false, true]);
    wb.store()
        .set_granted_control(&identity(), DeviceTrust::Gateway, false)
        .expect("off");
    assert_eq!(check(DeviceTrust::Gateway, "gateway off"), [false, false, false]);
}
