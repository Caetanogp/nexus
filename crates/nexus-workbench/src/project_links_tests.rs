use super::*;

fn db() -> Connection {
    let db = Connection::open_in_memory().expect("an in-memory database");
    db.execute_batch(SCHEMA).expect("the links schema");
    db
}

fn replace(db: &Connection, gateway: &str, links: &[ProjectLink]) {
    replace_automatic(db, gateway, links).expect("the links are replaced");
}

fn links(db: &Connection, gateway: &str) -> Vec<ProjectLink> {
    read(db, gateway).expect("the links read")
}

fn link(project: &str, local: &str, at: i64) -> ProjectLink {
    ProjectLink {
        gateway_project_id: project.into(),
        repo_key: "github.com/acme/web".into(),
        local_project_id: local.into(),
        manual: false,
        linked_at: at,
        rev: 0,
    }
}

/// A pick at revision `rev`, made at time `at`.
fn pick(project: &str, rev: i64, at: i64) -> ProjectLink {
    ProjectLink {
        manual: true,
        rev,
        ..link(project, "l1", at)
    }
}

#[test]
fn automatic_links_are_replaced_per_gateway_and_keep_when_they_were_made() {
    let db = db();
    replace(&db, "g1", &[link("p1", "l1", 10), link("p2", "l2", 10)]);
    replace(&db, "g2", &[link("p9", "l1", 10)]);
    replace(&db, "g1", &[link("p1", "l1", 99)]);
    assert_eq!(links(&db, "g1"), vec![link("p1", "l1", 10)]);
    assert_eq!(links(&db, "g2"), vec![link("p9", "l1", 10)]);
}

#[test]
fn only_a_folder_the_person_put_in_a_project_is_its_own_copy() {
    let db = db();
    replace(
        &db,
        "g1",
        &[
            link("p1", "shares-a-repo", 10),
            ProjectLink {
                manual: true,
                ..link("p1", "own", 10)
            },
        ],
    );
    let own = |local: &str| own_copy(&db, local).expect("the links read");
    assert!(own("own"));
    assert!(!own("shares-a-repo"));
    assert!(!own("plain"));
}

#[test]
fn a_manual_link_survives_an_automatic_refresh() {
    let db = db();
    db.execute(
        "insert into project_links values ('g1', 'p1', 'github.com/acme/web', 'l1', 1, 5, 0)",
        [],
    )
    .expect("a manual link");
    replace(&db, "g1", &[link("p1", "l1", 10), link("p2", "l2", 10)]);
    let found = links(&db, "g1");
    assert_eq!(found.len(), 2);
    assert!(found[0].manual && found[0].linked_at == 5);
    replace(&db, "g1", &[]);
    assert_eq!(links(&db, "g1").len(), 1);
}

#[test]
fn dropping_a_pick_ends_the_own_copy_in_that_gateway_only() {
    let db = db();
    let manual = |local: &str| ProjectLink {
        manual: true,
        ..link("p1", local, 5)
    };
    replace(&db, "g1", &[manual("l1"), link("p1", "l2", 10)]);
    replace(&db, "g2", &[manual("l1")]);
    drop_manual(&db, "g1", "l1", 0, 20).expect("dropped");
    assert_eq!(links(&db, "g1"), vec![link("p1", "l2", 10)], "the automatic link stays");
    assert_eq!(links(&db, "g2"), vec![manual("l1")], "another Gateway keeps its pick");
    drop_manual(&db, "g2", "l1", 0, 20).expect("dropped");
    assert!(!own_copy(&db, "l1").expect("the links read"));
}

/// Picks and drops from before revisions keep ordering by time.
#[test]
fn a_link_sent_before_the_drop_that_lands_after_it_stays_out() {
    let db = db();
    let manual = |at: i64| pick("p1", 0, at);
    put_manual(&db, "g1", &manual(5)).expect("linked");
    drop_manual(&db, "g1", "l1", 0, 20).expect("dropped");
    // The window's links of the first link, sent at 6 and at 20, arrive late.
    replace(&db, "g1", &[manual(6)]);
    replace(&db, "g1", &[manual(20)]);
    assert!(links(&db, "g1").is_empty(), "the drop wins");
    // A link made after the drop is saved, by either path; the store's own write even in the drop's millisecond.
    replace(&db, "g1", &[manual(30)]);
    assert_eq!(links(&db, "g1"), vec![manual(30)]);
    drop_manual(&db, "g1", "l1", 0, 40).expect("dropped");
    put_manual(&db, "g1", &manual(40)).expect("linked");
    assert_eq!(links(&db, "g1"), vec![manual(40)]);
}

#[test]
fn a_manual_link_given_is_saved_and_moves_its_folder_s_earlier_one() {
    let db = db();
    let manual = |project: &str, at: i64| pick(project, 0, at);
    replace(&db, "g1", &[manual("p1", 5), link("p2", "l2", 10)]);
    assert_eq!(links(&db, "g1"), vec![manual("p1", 5), link("p2", "l2", 10)]);
    // The same pick again keeps when it was made; the next refresh without it keeps it too.
    replace(&db, "g1", &[manual("p1", 99)]);
    assert_eq!(links(&db, "g1"), vec![manual("p1", 5)]);
    // Another pick for the folder moves it.
    replace(&db, "g1", &[manual("p3", 20)]);
    assert_eq!(links(&db, "g1"), vec![manual("p3", 20)]);
    // An automatic link for the folder's picked pair is dropped in its favour.
    replace(&db, "g1", &[link("p3", "l1", 30)]);
    assert_eq!(links(&db, "g1"), vec![manual("p3", 20)]);
}

/// A link at revision 2 and an unlink at revision 3, from an agent's action and from the window's links, reach the
/// store in each order: the unlink wins either way, and a write with an older revision changes nothing. The clock
/// runs backward between them, as it may.
#[test]
fn the_newer_revision_wins_in_every_order_whatever_the_clock_says() {
    let at_link = 50;
    let at_unlink = 10;
    for unlink_first in [false, true] {
        for through_window in [false, true] {
            let db = db();
            put_manual(&db, "g1", &pick("p1", 1, 1)).expect("the first pick");
            let link = || match through_window {
                true => replace(&db, "g1", &[pick("p2", 2, at_link)]),
                false => {
                    put_manual(&db, "g1", &pick("p2", 2, at_link)).expect("linked");
                }
            };
            let unlink = || {
                drop_manual(&db, "g1", "l1", 3, at_unlink).expect("unlinked");
            };
            if unlink_first {
                unlink();
                link();
            } else {
                link();
                unlink();
            }
            assert!(
                links(&db, "g1").is_empty(),
                "unlink first: {unlink_first}, through the window: {through_window}"
            );
            // A pick at revision 4 comes later than both, so it goes in by either path.
            assert!(put_manual(&db, "g1", &pick("p3", 4, 0)).expect("linked"));
            assert_eq!(links(&db, "g1"), vec![pick("p3", 4, 0)]);
            // The window's links still holding revision 2 change nothing.
            replace(&db, "g1", &[pick("p2", 2, at_link)]);
            assert!(!put_manual(&db, "g1", &pick("p2", 2, at_link)).expect("refused"));
            assert!(!drop_manual(&db, "g1", "l1", 3, at_unlink).expect("refused"));
            assert_eq!(links(&db, "g1"), vec![pick("p3", 4, 0)]);
        }
    }
}

/// The same write again, as a retry after a failed store write sends it a moment later, changes nothing more than the
/// first: the pick keeps when it was made.
#[test]
fn a_write_sent_again_changes_nothing() {
    let db = db();
    assert!(put_manual(&db, "g1", &pick("p1", 2, 5)).expect("linked"));
    assert!(put_manual(&db, "g1", &pick("p1", 2, 9)).expect("again"));
    assert_eq!(links(&db, "g1"), vec![pick("p1", 2, 5)]);
    // The folder's remote changed since: the retry's repository replaces the old one, and the time stays.
    let moved = ProjectLink {
        repo_key: "github.com/acme/site".into(),
        ..pick("p1", 2, 9)
    };
    assert!(put_manual(&db, "g1", &moved).expect("again"));
    assert_eq!(links(&db, "g1"), vec![ProjectLink { linked_at: 5, ..moved }]);
    assert!(drop_manual(&db, "g1", "l1", 3, 6).expect("unlinked"));
    assert!(drop_manual(&db, "g1", "l1", 3, 6).expect("again"));
    assert!(links(&db, "g1").is_empty());
}

/// Two picks of one folder in one batch of the window's links: the newer stays, whichever comes first.
#[test]
fn in_one_batch_the_newer_pick_of_a_folder_stays() {
    for newer_first in [true, false] {
        let db = db();
        let batch = match newer_first {
            true => [pick("p2", 8, 1), pick("p1", 7, 2)],
            false => [pick("p1", 7, 2), pick("p2", 8, 1)],
        };
        replace(&db, "g1", &batch);
        assert_eq!(links(&db, "g1"), vec![pick("p2", 8, 1)], "newer first: {newer_first}");
    }
}

/// An unlink older than the folder's pick changes nothing: the pick stays, and no drop is kept.
#[test]
fn an_unlink_older_than_the_pick_changes_nothing() {
    let db = db();
    put_manual(&db, "g1", &pick("p1", 8, 1)).expect("linked");
    assert!(!drop_manual(&db, "g1", "l1", 7, 2).expect("refused"));
    assert_eq!(links(&db, "g1"), vec![pick("p1", 8, 1)]);
    assert_eq!(drop_order(&db, "g1", "l1").expect("the drops read"), None);
}

/// From before revisions, a move to another project saved in the pick's millisecond still moves the folder.
#[test]
fn a_move_in_the_picks_millisecond_from_before_revisions_moves_the_folder() {
    let db = db();
    replace(&db, "g1", &[pick("p1", 0, 100)]);
    replace(&db, "g1", &[pick("p2", 0, 100)]);
    assert_eq!(links(&db, "g1"), vec![pick("p2", 0, 100)]);
}
