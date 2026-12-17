//! The person's answer to "Enable Remote control on this computer?", per account, kept on this computer only
//! (`device_link::consent`). Nothing from Gateway writes this table.

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, sql};
use crate::session_sync::Identity;

pub(super) const SCHEMA: &str = "
create table if not exists remote_control_consent (
  scope text not null, owner text not null, answer integer not null, answered_at integer not null,
  primary key(scope,owner)
);
";

impl Store {
    /// The person's answer for `identity`: None while they have not answered on this computer.
    pub(crate) fn remote_control_consent(&self, identity: &Identity) -> Result<Option<bool>> {
        self.db
            .query_row(
                "select answer from remote_control_consent where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
                |row| row.get::<_, bool>(0),
            )
            .optional()
            .map_err(sql)
    }

    pub(crate) fn set_remote_control_consent(&self, identity: &Identity, answer: bool, at: i64) -> Result<()> {
        self.db
            .execute(
                "insert into remote_control_consent(scope,owner,answer,answered_at) values(?1,?2,?3,?4)
                 on conflict(scope,owner) do update set answer=excluded.answer, answered_at=excluded.answered_at",
                params![identity.scope, identity.user, answer, at],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// Forgets the person's answer for `identity`: the next sign-in asks again.
    pub(crate) fn forget_remote_control_consent(&self, identity: &Identity) -> Result<()> {
        self.db
            .execute(
                "delete from remote_control_consent where scope=?1 and owner=?2",
                params![identity.scope, identity.user],
            )
            .map(|_| ())
            .map_err(sql)
    }
}
