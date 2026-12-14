// The test plays the runner, the one writer of the store: it opens it for writing on purpose.
#![allow(clippy::disallowed_methods)]

use std::time::{Duration, Instant};

use nexus_workbench::reader::STORE_FILE;
use nexus_workbench::store::Store;

/// The UI thread opens the store on a click (New session's project defaults, a scope change). A running session holds
/// the write lock for as long as it writes. The open must not wait for it.
#[test]
fn an_open_does_not_wait_for_a_running_session_s_write() {
    let data = tempfile::tempdir().expect("a temporary folder");
    let file = data.path().join(STORE_FILE);
    let project = Store::open(&file)
        .expect("the runner's store")
        .add_project(data.path(), 1)
        .expect("a project");
    let session = rusqlite::Connection::open(&file).expect("a second writer");
    session
        .execute_batch("begin immediate; update projects set pinned = 1;")
        .expect("the session takes the write lock");

    let started = Instant::now();
    let store = super::open_in(data.path()).expect("the store opens").expect("a store");
    let found = store.project(&project.id).expect("the project reads");
    let took = started.elapsed();
    session.execute_batch("commit").expect("the session commits");

    assert_eq!(found.map(|found| found.id), Some(project.id));
    assert!(took < Duration::from_millis(500), "the open waited {took:?}");
}

#[test]
fn no_store_file_opens_none() {
    let data = tempfile::tempdir().expect("a temporary folder");
    assert!(super::open_in(data.path()).expect("the folder reads").is_none());
}
