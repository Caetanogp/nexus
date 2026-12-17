use super::*;
use crate::store::Store;

const OLD: &str = "https://gw.test|acme-old";
const NEW: &str = "https://gw.test|acme";
const OTHER: &str = "https://gw.test|globex";

fn store() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("test setup");
    let path = dir.path().join("workbench.sqlite3");
    drop(Store::open(&path).expect("test setup"));
    (dir, path)
}

fn thread(db: &Connection, id: &str, scope: &str) {
    db.execute(
        "insert into threads (id, project_id, scope, title, agent, permission_mode, via, status, native_id, created_at,
         updated_at) values (?1, 'p1', ?2, ?1, 'claude', 'default', 'subscription', 'idle', '', 1, 1)",
        [id, scope],
    )
    .expect("test setup");
}

fn preference(db: &Connection, scope: &str, value: &str) {
    db.execute(
        "insert into session_start_preferences values (?1, 'me', 'p1', ?2)",
        [scope, value],
    )
    .expect("test setup");
}

fn scope_of(db: &Connection, table: &str, key: &str, value: &str) -> Vec<String> {
    let mut statement = db
        .prepare(&format!("select scope from {table} where {key} = ?1 order by scope"))
        .expect("test setup");
    statement
        .query_map([value], |row| row.get(0))
        .expect("test setup")
        .collect::<Result<_, _>>()
        .expect("test setup")
}

#[test]
fn a_rename_moves_every_session_and_scoped_row_and_leaves_other_orgs_alone() {
    let (_dir, path) = store();
    let db = Connection::open(&path).expect("test setup");
    thread(&db, "t1", OLD);
    thread(&db, "t2", OLD);
    thread(&db, "t3", OTHER);
    preference(&db, OLD, "worktree");
    preference(&db, OTHER, "here");
    db.execute(
        "insert into schedules (id, scope, project_id, body) values ('s1', ?1, 'p1', '{}')",
        [OLD],
    )
    .expect("test setup");

    let moved = rename(&path, OLD, NEW).expect("test setup");

    assert_eq!(moved, Moved { rows: 4, kept: 0 });
    assert_eq!(scope_of(&db, "threads", "id", "t1"), [NEW]);
    assert_eq!(scope_of(&db, "threads", "id", "t2"), [NEW]);
    assert_eq!(scope_of(&db, "threads", "id", "t3"), [OTHER]);
    assert_eq!(scope_of(&db, "schedules", "id", "s1"), [NEW]);
    assert_eq!(
        scope_of(&db, "session_start_preferences", "identity", "me"),
        [NEW, OTHER]
    );
    let store = Store::open(&path).expect("test setup");
    assert_eq!(store.threads(NEW).expect("test setup").len(), 2);
    assert!(store.threads(OLD).expect("test setup").is_empty());
    assert_eq!(store.threads(OTHER).expect("test setup").len(), 1);
}

#[test]
fn a_second_run_moves_nothing_and_the_new_keys_rows_win_a_clash() {
    let (_dir, path) = store();
    let db = Connection::open(&path).expect("test setup");
    thread(&db, "t1", OLD);
    thread(&db, "t2", NEW);
    preference(&db, OLD, "worktree");
    preference(&db, NEW, "here");

    assert_eq!(rename(&path, OLD, NEW).expect("test setup"), Moved { rows: 1, kept: 1 });
    assert_eq!(rename(&path, OLD, NEW).expect("test setup"), Moved { rows: 0, kept: 1 });

    assert_eq!(scope_of(&db, "threads", "id", "t1"), [NEW]);
    assert_eq!(scope_of(&db, "threads", "id", "t2"), [NEW]);
    let kept: String = db
        .query_row(
            "select preference from session_start_preferences where scope = ?1",
            [NEW],
            |row| row.get(0),
        )
        .expect("test setup");
    assert_eq!(kept, "here");
}

#[test]
fn no_store_and_the_same_name_move_nothing() {
    let dir = tempfile::tempdir().expect("test setup");
    let missing = dir.path().join("workbench.sqlite3");
    assert_eq!(rename(&missing, OLD, NEW).expect("test setup"), Moved::default());
    assert!(!missing.exists());
    assert!(
        scopes_with_prefix(&missing, "https://gw.test|")
            .expect("test setup")
            .is_empty()
    );
    let (_dir, path) = store();
    assert_eq!(rename(&path, NEW, NEW).expect("test setup"), Moved::default());
}

#[test]
fn the_scopes_of_one_gateway_are_listed_once_each() {
    let (_dir, path) = store();
    let db = Connection::open(&path).expect("test setup");
    thread(&db, "t1", OLD);
    thread(&db, "t2", OLD);
    thread(&db, "t3", OTHER);
    thread(&db, "t4", "https://other.test|acme-old");
    thread(&db, "t5", "|");
    let scopes = scopes_with_prefix(&path, "https://gw.test|").expect("test setup");
    assert_eq!(scopes.into_iter().collect::<Vec<_>>(), [OLD, OTHER]);
}
