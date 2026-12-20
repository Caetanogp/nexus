//! Where a Gateway project's repositories are on this computer. A link ties one Gateway project and one of its
//! repositories to a local project (a folder in `projects`). Local sessions keep their local `project_id`; the link
//! only tells the desktop's sidebar which Gateway project's group they show in.
//!
//! Links are kept per Gateway and organization (`gateway`), so a folder can belong to a project in each. The desktop
//! makes the automatic ones, by git remote, and replaces them all at once; a link the person makes later (`manual`)
//! is never replaced by that.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::store::sql;

pub(crate) const SCHEMA: &str = "
create table if not exists project_links (
  gateway text not null,
  gateway_project_id text not null,
  repo_key text not null,
  local_project_id text not null,
  manual integer not null default 0,
  linked_at integer not null,
  primary key (gateway, gateway_project_id, local_project_id)
);
create table if not exists project_link_drops (
  gateway text not null,
  local_project_id text not null,
  dropped_at integer not null,
  primary key (gateway, local_project_id)
);
";

/// One link: a Gateway project's repository, in a local project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLink {
    pub gateway_project_id: String,
    /// The repository both name, as `host/owner/name` in lower case.
    pub repo_key: String,
    pub local_project_id: String,
    /// Made by the person, not by matching remotes: an automatic refresh keeps it.
    #[serde(default)]
    pub manual: bool,
    /// When it was made (ms since 1970).
    pub linked_at: i64,
}

/// The links kept for `gateway`, in a stable order.
pub(crate) fn read(db: &Connection, gateway: &str) -> crate::Result<Vec<ProjectLink>> {
    let mut statement = db
        .prepare(
            "select gateway_project_id, repo_key, local_project_id, manual, linked_at from project_links
             where gateway = ?1 order by gateway_project_id, local_project_id",
        )
        .map_err(sql)?;
    let rows = statement
        .query_map([gateway], |row| {
            Ok(ProjectLink {
                gateway_project_id: row.get(0)?,
                repo_key: row.get(1)?,
                local_project_id: row.get(2)?,
                manual: row.get::<_, i64>(3)? != 0,
                linked_at: row.get(4)?,
            })
        })
        .map_err(sql)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql)
}

/// Whether local project `local` is a Gateway project's own copy here: the person put it in one (a manual link), in
/// any Gateway. A folder that only shares a repository with a project (an automatic link) is not.
pub(crate) fn own_copy(db: &Connection, local: &str) -> crate::Result<bool> {
    db.query_row(
        "select exists(select 1 from project_links where local_project_id = ?1 and manual = 1)",
        [local],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// Replace `gateway`'s automatic links with the automatic ones in `links`, in one transaction. Manual links stay. A
/// manual link in `links` is saved: it moves its folder's earlier manual link, if any. A manual link made before its
/// folder's pick was dropped ([`drop_manual`]) is late, from a write sent before the drop, and is left out. An automatic
/// link that names the same pair as a manual one is dropped. A link that was there keeps when it was made.
pub(crate) fn replace_automatic(db: &Connection, gateway: &str, links: &[ProjectLink]) -> crate::Result<()> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let kept = read(&tx, gateway)?;
    tx.execute("delete from project_links where gateway = ?1 and manual = 0", [gateway])
        .map_err(sql)?;
    for link in links.iter().filter(|link| link.manual) {
        let same = kept.iter().find(|old| {
            old.manual
                && old.gateway_project_id == link.gateway_project_id
                && old.local_project_id == link.local_project_id
        });
        if same.is_some() || dropped_after(&tx, gateway, link)? {
            continue;
        }
        put(&tx, gateway, link)?;
    }
    for link in links.iter().filter(|link| !link.manual) {
        let linked_at = kept
            .iter()
            .find(|old| {
                old.gateway_project_id == link.gateway_project_id && old.local_project_id == link.local_project_id
            })
            .map_or(link.linked_at, |old| old.linked_at);
        tx.execute(
            "insert or ignore into project_links
               (gateway, gateway_project_id, repo_key, local_project_id, manual, linked_at)
             values (?1, ?2, ?3, ?4, 0, ?5)",
            params![
                gateway,
                link.gateway_project_id,
                link.repo_key,
                link.local_project_id,
                linked_at
            ],
        )
        .map_err(sql)?;
    }
    tx.commit().map_err(sql)
}

/// Save manual `link`: it moves its folder's earlier manual link in `gateway`, if any.
fn put(db: &Connection, gateway: &str, link: &ProjectLink) -> crate::Result<()> {
    db.execute(
        "delete from project_links where gateway = ?1 and local_project_id = ?2 and manual = 1",
        params![gateway, link.local_project_id],
    )
    .map_err(sql)?;
    db.execute(
        "insert or replace into project_links
           (gateway, gateway_project_id, repo_key, local_project_id, manual, linked_at)
         values (?1, ?2, ?3, ?4, 1, ?5)",
        params![
            gateway,
            link.gateway_project_id,
            link.repo_key,
            link.local_project_id,
            link.linked_at
        ],
    )
    .map(drop)
    .map_err(sql)
}

/// Whether `link`'s folder had its pick dropped at or after `link` was made.
fn dropped_after(db: &Connection, gateway: &str, link: &ProjectLink) -> crate::Result<bool> {
    db.query_row(
        "select exists(select 1 from project_link_drops
           where gateway = ?1 and local_project_id = ?2 and dropped_at >= ?3)",
        params![gateway, link.local_project_id, link.linked_at],
        |row| row.get(0),
    )
    .map_err(sql)
}

/// The person put local project `link`'s folder in `link`'s project just now: saved at once, not when the window's
/// next links arrive. It is newer than any drop the store has, so it is saved even in the drop's millisecond.
pub(crate) fn put_manual(db: &Connection, gateway: &str, link: &ProjectLink) -> crate::Result<()> {
    put(
        db,
        gateway,
        &ProjectLink {
            manual: true,
            ..link.clone()
        },
    )
}

/// The person took local project `local` out of `gateway`'s project at `at` (ms since 1970): its pick goes, and it is
/// no longer that project's own copy. A manual link made before `at` that arrives later is left out. Automatic links
/// stay: the next refresh decides those.
pub(crate) fn drop_manual(db: &Connection, gateway: &str, local: &str, at: i64) -> crate::Result<()> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    tx.execute(
        "delete from project_links where gateway = ?1 and local_project_id = ?2 and manual = 1",
        params![gateway, local],
    )
    .map_err(sql)?;
    tx.execute(
        "insert into project_link_drops (gateway, local_project_id, dropped_at) values (?1, ?2, ?3)
         on conflict (gateway, local_project_id) do update set dropped_at = max(dropped_at, excluded.dropped_at)",
        params![gateway, local, at],
    )
    .map_err(sql)?;
    tx.commit().map_err(sql)
}

#[cfg(test)]
mod tests {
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
            "insert into project_links values ('g1', 'p1', 'github.com/acme/web', 'l1', 1, 5)",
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
        drop_manual(&db, "g1", "l1", 20).expect("dropped");
        assert_eq!(links(&db, "g1"), vec![link("p1", "l2", 10)], "the automatic link stays");
        assert_eq!(links(&db, "g2"), vec![manual("l1")], "another Gateway keeps its pick");
        drop_manual(&db, "g2", "l1", 20).expect("dropped");
        assert!(!own_copy(&db, "l1").expect("the links read"));
    }

    #[test]
    fn a_link_sent_before_the_drop_that_lands_after_it_stays_out() {
        let db = db();
        let manual = |at: i64| ProjectLink {
            manual: true,
            ..link("p1", "l1", at)
        };
        put_manual(&db, "g1", &manual(5)).expect("linked");
        drop_manual(&db, "g1", "l1", 20).expect("dropped");
        // The window's links of the first link, sent at 6 and at 20, arrive late.
        replace(&db, "g1", &[manual(6)]);
        replace(&db, "g1", &[manual(20)]);
        assert!(links(&db, "g1").is_empty(), "the drop wins");
        // A link made after the drop is saved, by either path; the store's own write even in the drop's millisecond.
        replace(&db, "g1", &[manual(30)]);
        assert_eq!(links(&db, "g1"), vec![manual(30)]);
        drop_manual(&db, "g1", "l1", 40).expect("dropped");
        put_manual(&db, "g1", &manual(40)).expect("linked");
        assert_eq!(links(&db, "g1"), vec![manual(40)]);
    }

    #[test]
    fn a_manual_link_given_is_saved_and_moves_its_folder_s_earlier_one() {
        let db = db();
        let manual = |project: &str, at: i64| ProjectLink {
            manual: true,
            ..link(project, "l1", at)
        };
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
}
