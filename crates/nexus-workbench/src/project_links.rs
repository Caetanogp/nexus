//! Where a Gateway project's repositories are on this computer. A link ties one Gateway project and one of its
//! repositories to a local project (a folder in `projects`). Local sessions keep their local `project_id`; the link
//! only tells the desktop's sidebar which Gateway project's group they show in.
//!
//! Links are kept per Gateway and organization (`gateway`), so a folder can belong to a project in each. The desktop
//! makes the automatic ones, by git remote, and replaces them all at once; a link the person makes later (`manual`)
//! is never replaced by that.
//!
//! A pick (a manual link) and a drop carry the revision the desktop's groups file gave them (`rev`), which grows with
//! each pick or drop. The writers of the window, its links and an agent's action reach the store in any order, so each
//! write applies only when it is newer than what the store has for that folder: by revision, then by time. A pick or
//! drop from before revisions has revision 0, so any later one wins over it.

use rusqlite::{Connection, OptionalExtension, params};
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
  rev integer not null default 0,
  primary key (gateway, gateway_project_id, local_project_id)
);
create table if not exists project_link_drops (
  gateway text not null,
  local_project_id text not null,
  dropped_at integer not null,
  rev integer not null default 0,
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
    /// A pick's revision in the desktop's groups file. 0 for an automatic link, or a pick from before revisions.
    #[serde(default)]
    pub rev: i64,
}

impl ProjectLink {
    /// The order of a pick against another pick or a drop of its folder: by revision, then by time.
    fn order(&self) -> (i64, i64) {
        (self.rev, self.linked_at)
    }
}

/// The links kept for `gateway`, in a stable order.
pub(crate) fn read(db: &Connection, gateway: &str) -> crate::Result<Vec<ProjectLink>> {
    let mut statement = db
        .prepare(
            "select gateway_project_id, repo_key, local_project_id, manual, linked_at, rev from project_links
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
                rev: row.get(5)?,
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
/// manual link in `links` is saved when it is newer than its folder's pick and drop in the store: it moves the folder's
/// earlier pick, if any. One no newer is from a window that hasn't seen a later change, and is left out. The same pick
/// again keeps when it was made. An automatic
/// link that names the same pair as a manual one is dropped. A link that was there keeps when it was made.
pub(crate) fn replace_automatic(db: &Connection, gateway: &str, links: &[ProjectLink]) -> crate::Result<()> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let kept = read(&tx, gateway)?;
    tx.execute("delete from project_links where gateway = ?1 and manual = 0", [gateway])
        .map_err(sql)?;
    // Each link is checked against the store as it stands, earlier links of this batch included.
    for link in links.iter().filter(|link| link.manual) {
        // The same pick again keeps when it was made, unless a later revision made it again.
        let newer_pick = match pick_of(&tx, gateway, &link.local_project_id)? {
            None => true,
            Some((project, (rev, _))) if project == link.gateway_project_id => rev < link.rev,
            Some((_, order)) => moves(order, link.order()),
        };
        let newer_drop = drop_order(&tx, gateway, &link.local_project_id)?.is_none_or(|drop| drop < link.order());
        if newer_pick && newer_drop {
            put(&tx, gateway, link)?;
        }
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
           (gateway, gateway_project_id, repo_key, local_project_id, manual, linked_at, rev)
         values (?1, ?2, ?3, ?4, 1, ?5, ?6)",
        params![
            gateway,
            link.gateway_project_id,
            link.repo_key,
            link.local_project_id,
            link.linked_at,
            link.rev
        ],
    )
    .map(drop)
    .map_err(sql)
}

/// The order of `local`'s last drop in `gateway`, if any: by revision, then by time.
fn drop_order(db: &Connection, gateway: &str, local: &str) -> crate::Result<Option<(i64, i64)>> {
    db.query_row(
        "select rev, dropped_at from project_link_drops where gateway = ?1 and local_project_id = ?2",
        params![gateway, local],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .map_err(sql)
}

/// `local`'s pick in `gateway`, if any: its project and its order.
fn pick_of(db: &Connection, gateway: &str, local: &str) -> crate::Result<Option<(String, (i64, i64))>> {
    db.query_row(
        "select gateway_project_id, rev, linked_at from project_links
         where gateway = ?1 and local_project_id = ?2 and manual = 1",
        params![gateway, local],
        |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))),
    )
    .optional()
    .map_err(sql)
}

/// Whether a pick of another project at `order` moves the folder from its pick at `kept`. A tie moves it: two different
/// picks share an order only from before revisions, in one millisecond, and the later write was the later pick.
fn moves(kept: (i64, i64), order: (i64, i64)) -> bool {
    kept <= order
}

/// The person put local project `link`'s folder in `link`'s project: an agent's action writes it at once, not when the
/// window's next links arrive. It applies unless the store has a newer pick or drop for the folder; it wins a tie, so a
/// pick from before revisions is saved even in its drop's millisecond. The same pick at the same revision is already
/// there: it keeps when it was made, and takes the repository given. Answers whether the store holds it now.
pub(crate) fn put_manual(db: &Connection, gateway: &str, link: &ProjectLink) -> crate::Result<bool> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let order = link.order();
    let pick = pick_of(&tx, gateway, &link.local_project_id)?;
    if let Some((project, (rev, _))) = &pick
        && *project == link.gateway_project_id
        && *rev == link.rev
        && link.rev > 0
    {
        // The folder's remote may have changed since: its repository follows.
        tx.execute(
            "update project_links set repo_key = ?3 where gateway = ?1 and local_project_id = ?2 and manual = 1",
            params![gateway, link.local_project_id, link.repo_key],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        return Ok(true);
    }
    let newest = pick.is_none_or(|(_, kept)| moves(kept, order))
        && drop_order(&tx, gateway, &link.local_project_id)?.is_none_or(|drop| drop <= order);
    if newest {
        put(
            &tx,
            gateway,
            &ProjectLink {
                manual: true,
                ..link.clone()
            },
        )?;
    }
    tx.commit().map_err(sql)?;
    Ok(newest)
}

/// The person took local project `local` out of `gateway`'s project, at revision `rev` and time `at` (ms since 1970):
/// its pick goes unless the store has a newer one, and the drop is kept, so a pick no newer that arrives later is left
/// out. A drop older than the folder's pick changes nothing. Automatic links stay: the next refresh decides those.
/// Answers whether the pick went (or none was there).
pub(crate) fn drop_manual(db: &Connection, gateway: &str, local: &str, rev: i64, at: i64) -> crate::Result<bool> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    let order = (rev, at);
    let newest = pick_of(&tx, gateway, local)?.is_none_or(|(_, pick)| pick <= order);
    if !newest {
        return Ok(false);
    }
    tx.execute(
        "delete from project_links where gateway = ?1 and local_project_id = ?2 and manual = 1",
        params![gateway, local],
    )
    .map_err(sql)?;
    if drop_order(&tx, gateway, local)?.is_none_or(|drop| drop < order) {
        tx.execute(
            "insert into project_link_drops (gateway, local_project_id, dropped_at, rev) values (?1, ?2, ?3, ?4)
             on conflict (gateway, local_project_id) do update set dropped_at = excluded.dropped_at, rev = excluded.rev",
            params![gateway, local, at, rev],
        )
        .map_err(sql)?;
    }
    tx.commit().map_err(sql)?;
    Ok(newest)
}

#[cfg(test)]
#[path = "project_links_tests.rs"]
mod tests;
