use rusqlite::{OptionalExtension, params};

use super::{Reader, Store, sql};
use crate::Result;

pub(crate) struct LinkedReport {
    pub id: i64,
    pub after_seq: i64,
    /// The whole report, or a long one's start ([`crate::linked::results::report_head`]).
    pub text: String,
    /// The report is longer than `text`: its whole text is in `linked_report_texts`.
    pub long: bool,
    /// A long report's last `Tests:` line, from its whole text.
    pub tests: Option<String>,
}

macro_rules! watch_turn {
    ($body:literal) => {
        concat!(
            "case when json_valid(",
            $body,
            ") then json_extract(",
            $body,
            ", '$.kind') = 'watchTurn' end"
        )
    };
}

// `threads.idle_reaped`, the durable permission to resume a non-live parent for child results:
// 0, unset: a parent of one is armed at startup;
// 1, armed: the sweep resumes it once a child's result is unread;
// 2, held: the person stopped, halted or archived it, its crew paused, or a launch or resume for results failed. Only
//    its next run arms it again.

pub(super) const WATCH_TURNS_INDEX: &str = concat!(
    "create index if not exists events_watch_turns on events (thread_id, seq, body) where ",
    watch_turn!("body"),
);

pub(super) const ARMED_PARENTS_WITH_RESULTS: &str = concat!(
    "select p.id from known_threads p
where p.scope = ?1 and p.idle_reaped = 1 and p.archived = 0 and p.halt is null
  and exists (
    select 1 from known_threads c where c.parent_thread_id = p.id and (
      exists (select 1 from linked_reports r where r.thread_id = c.id)
      or (
        (c.delivered_seq = 0
          or exists (select 1 from linked_subscriptions s where s.thread_id = c.id)
          or exists (select 1 from rewound_linked_results w where w.thread_id = c.id and w.seq > c.delivered_seq)
          or exists (
            select 1 from events m
            where m.thread_id = c.id and m.seq > c.delivered_seq
              and case when json_valid(m.body) then
                  json_extract(m.body, '$.kind') = 'user' and json_extract(m.body, '$.from.kind') = 'session'
              end
          )
          or exists (
            select 1 from events n
            where n.thread_id = c.id and n.seq > c.delivered_seq and ",
    watch_turn!("n.body"),
    "
          ))
        and exists (
          select 1 from events e where e.thread_id = c.id and e.seq > c.delivered_seq
            and case when json_valid(e.body) then json_extract(e.body, '$.kind') end = 'turnEnd'
        )
      )
    )
  )"
);

pub(super) const WATCH_CHAIN_AFTER: &str = concat!(
    "select json_extract(n.body, '$.chainAfter')
        from events n join events e on e.thread_id = n.thread_id and e.seq = ?3
        where n.thread_id = ?1 and n.seq > ?2 and n.seq < ?3
          and ",
    watch_turn!("n.body"),
    "
          and case when json_valid(n.body) and json_valid(e.body) then
              json_extract(n.body, '$.turnId') = json_extract(e.body, '$.turnId')
          end
          and not exists (
              select 1 from events r where r.thread_id = n.thread_id and r.seq > ?2 and r.seq < ?3
                and case when json_valid(r.body) then json_extract(r.body, '$.kind') end in ('revert', 'rewind')
          )
          and not exists (
              select 1 from events r where r.thread_id = n.thread_id and r.seq > ?3
                and case (case when json_valid(r.body) then json_extract(r.body, '$.kind') end)
                    when 'revert' then json_extract(r.body, '$.turn') < ?3
                    when 'rewind' then json_extract(r.body, '$.before') <= ?3
                end
          )
        order by n.seq desc limit 1",
);

pub(super) const UNREAD_WATCH_ENDS: &str = concat!(
    "select (
        select case when json_valid(e.body) and json_valid(n.body) then
            case when json_extract(e.body, '$.turnId') = json_extract(n.body, '$.turnId') then e.seq end
        end
        from events e where e.thread_id = n.thread_id and e.seq > n.seq and e.seq < ?3
          and case when json_valid(e.body) then json_extract(e.body, '$.kind') = 'turnEnd' end
        order by e.seq limit 1
    )
    from events n where n.thread_id = ?1 and n.seq > ?2 and n.seq < ?3 and ",
    watch_turn!("n.body"),
    " order by n.seq desc",
);

pub(super) const HAS_PARENT_MESSAGE: &str = "with recursive parents(id, until) as (
    values (?2, 9223372036854775807)
    union
    select json_extract(t.handoff_from, '$.threadId'), min(parents.until, coalesce(t.handoff_at, t.created_at))
    from parents join threads t on t.id = parents.id where t.handoff_from is not null
)
select exists (
    select 1 from events m
    where m.thread_id = ?1 and m.seq > ?3 and m.seq < ?4
      and case when json_valid(m.body) then
          json_extract(m.body, '$.kind') = 'user' and json_extract(m.body, '$.from.kind') = 'session'
      end
      and exists (
          select 1 from parents
          where id = case when json_valid(m.body) then json_extract(m.body, '$.from.threadId') end
            and m.at <= until
      )
      and not exists (
          select 1 from events e where e.thread_id = m.thread_id and e.seq > m.seq
            and case (case when json_valid(e.body) then json_extract(e.body, '$.kind') end)
              when 'queueCancel' then json_extract(e.body, '$.seq') = m.seq
              when 'revert' then json_extract(e.body, '$.turn') < m.seq
              when 'rewind' then json_extract(e.body, '$.before') <= m.seq
            end
      )
)";

impl Reader {
    /// Whether a non-live parent may be resumed for pending child results.
    pub(crate) fn result_resume_armed(&self, id: &str) -> Result<bool> {
        self.with(|db| {
            db.prepare_cached("select idle_reaped = 1 from threads where id = ?1")
                .map_err(sql)?
                .query_row([id], |row| row.get(0))
                .optional()
                .map(|marked| marked.unwrap_or(false))
                .map_err(sql)
        })
    }

    /// Armed parents with a queued report or a possible owed turn.
    /// The result view checks the sender, rewinds and background holds.
    pub(crate) fn armed_parents_with_results(&self, scope: &str) -> Result<Vec<String>> {
        self.with(|db| {
            let mut query = db.prepare_cached(ARMED_PARENTS_WITH_RESULTS).map_err(sql)?;
            let rows = query.query_map([scope], |row| row.get(0)).map_err(sql)?;
            rows.collect::<rusqlite::Result<_>>().map_err(sql)
        })
    }

    /// A message from the current parent or a predecessor before it handed off.
    pub(crate) fn has_parent_message(&self, child: &str, parent: &str, after: i64, end: i64) -> Result<bool> {
        self.with(|db| {
            db.prepare_cached(HAS_PARENT_MESSAGE)
                .map_err(sql)?
                .query_row(params![child, parent, after, end], |row| row.get(0))
                .map_err(sql)
        })
    }

    pub(crate) fn watch_chain_after(&self, child: &str, after: i64, end: i64) -> Result<Option<i64>> {
        self.with(|db| {
            db.prepare_cached(WATCH_CHAIN_AFTER)
                .map_err(sql)?
                .query_row(params![child, after, end], |row| row.get::<_, Option<i64>>(0))
                .optional()
                .map(Option::flatten)
                .map_err(sql)
        })
    }

    pub(crate) fn unread_watch_ends(&self, child: &str, after: i64, before: i64) -> Result<Vec<i64>> {
        self.with(|db| {
            let mut query = db.prepare_cached(UNREAD_WATCH_ENDS).map_err(sql)?;
            let rows = query
                .query_map(params![child, after, before], |row| row.get::<_, Option<i64>>(0))
                .map_err(sql)?;
            Ok(rows
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sql)?
                .into_iter()
                .flatten()
                .collect())
        })
    }

    pub(crate) fn child_subscription_end(&self, child: &str) -> Result<Option<i64>> {
        self.with(|db| {
            db.prepare_cached(
                "select min(e.seq) from linked_subscriptions s
                 join events e on e.thread_id = s.thread_id and e.seq > s.after_seq
                 where s.thread_id = ?1 and json_extract(e.body, '$.kind') = 'turnEnd'",
            )
            .map_err(sql)?
            .query_row([child], |row| row.get(0))
            .map_err(sql)
        })
    }

    /// The last receipt a rewind took out of the parent's conversation.
    pub(crate) fn rewound_result(&self, child: &str) -> Result<Option<i64>> {
        self.with(|db| {
            db.prepare_cached("select seq from rewound_linked_results where thread_id = ?1")
                .map_err(sql)?
                .query_row([child], |row| row.get(0))
                .optional()
                .map_err(sql)
        })
    }

    pub(crate) fn linked_reports(&self, child: &str) -> Result<Vec<LinkedReport>> {
        self.with(|db| {
            let mut query = db
                .prepare_cached(
                    "select r.id, r.after_seq, r.text, l.id is not null, l.tests from linked_reports r
                     left join linked_report_texts l on l.thread_id = r.thread_id and l.id = r.id
                     where r.thread_id = ?1 order by r.id",
                )
                .map_err(sql)?;
            let rows = query
                .query_map([child], |row| {
                    Ok(LinkedReport {
                        id: row.get(0)?,
                        after_seq: row.get(1)?,
                        text: row.get(2)?,
                        long: row.get(3)?,
                        tests: row.get(4)?,
                    })
                })
                .map_err(sql)?;
            rows.collect::<rusqlite::Result<_>>().map_err(sql)
        })
    }

    pub(crate) fn linked_report_parents(&self) -> Result<Vec<String>> {
        self.with(|db| {
            let mut query = db
                .prepare_cached(
                    "select distinct t.parent_thread_id from linked_reports r
                 join known_threads t on t.id = r.thread_id join known_threads p on p.id=t.parent_thread_id",
                )
                .map_err(sql)?;
            let rows = query.query_map([], |row| row.get(0)).map_err(sql)?;
            rows.collect::<rusqlite::Result<_>>().map_err(sql)
        })
    }

    /// The whole text of long report `id` that `child` sent `parent`. It stays after the parent read the report's
    /// preview, so the parent can read it in pages, until `child` is deleted.
    pub(crate) fn linked_report_text(&self, child: &str, id: i64, parent: &str) -> Result<Option<String>> {
        self.with(|db| {
            db.prepare_cached(
                "select text from linked_report_texts where thread_id = ?1 and id = ?2 and parent_thread_id = ?3",
            )
            .map_err(sql)?
            .query_row(params![child, id, parent], |row| row.get(0))
            .optional()
            .map_err(sql)
        })
    }

    pub(crate) fn has_linked_report(&self, child: &str, id: Option<i64>) -> Result<bool> {
        self.with(|db| {
            db.prepare_cached(
                "select exists (
                    select 1 from linked_reports where thread_id = ?1 and (?2 is null or id = ?2)
                )",
            )
            .map_err(sql)?
            .query_row(params![child, id], |row| row.get(0))
            .map_err(sql)
        })
    }
}

impl Store {
    /// Enables automatic result resume for an unhalted, unarchived session with children.
    pub(crate) fn arm_result_resume(&self, id: &str) -> Result<bool> {
        self.db
            .execute(
                "update threads set idle_reaped = 1 where id = ?1 and halt is null and archived = 0
                 and exists (select 1 from threads c where c.parent_thread_id = ?1)",
                [id],
            )
            .map(|rows| rows != 0)
            .map_err(sql)
    }

    /// Leaves pending results for the next person message or successful run: the session is held (2), so no restart
    /// arms it again.
    pub(crate) fn disarm_result_resume(&self, id: &str) -> Result<()> {
        self.db
            .execute("update threads set idle_reaped = 2 where id = ?1", [id])
            .map(|_| ())
            .map_err(sql)
    }

    /// Holds a session that was never armed. An armed one stays armed: its next resume decides.
    pub(crate) fn hold_unarmed_result_resume(&self, id: &str) -> Result<()> {
        self.db
            .execute(
                "update threads set idle_reaped = 2 where id = ?1 and idle_reaped = 0",
                [id],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// Revokes result resume throughout a paused tree in one write.
    pub(crate) fn disarm_tree_result_resumes(&self, root: &str) -> Result<()> {
        self.db
            .execute(
                "with recursive crew(id) as (values (?1)
                 union select t.id from threads t join crew c on t.parent_thread_id = c.id)
                 update threads set idle_reaped = 2 where idle_reaped != 2 and id in (select id from crew)",
                [root],
            )
            .map(|_| ())
            .map_err(sql)
    }

    /// At startup: arms each parent that nothing held and that still has a subsession, so the sweep resumes it once a
    /// child's result is unread. Its agent ended when Nexus quit, crashed or restarted.
    pub(crate) fn arm_parents_left_with_crew(&self) -> Result<usize> {
        self.db
            .execute(
                "update threads set idle_reaped = 1
                 where idle_reaped = 0 and archived = 0 and halt is null and known_identity(agent, via)
                   and exists (select 1 from threads c where c.parent_thread_id = threads.id and c.archived = 0)",
                [],
            )
            .map_err(sql)
    }

    /// The next finished turn after the call. A repeated call keeps the same outstanding subscription.
    pub(crate) fn subscribe_to_child(&self, parent: &str, child: &str) -> Result<bool> {
        let rows = self
            .db
            .execute(
                "insert into linked_subscriptions (thread_id, after_seq)
             select id, coalesce((select max(seq) from events
                 where thread_id = ?2 and json_extract(body, '$.kind') = 'turnEnd'), 0)
             from threads where id = ?2 and parent_thread_id = ?1
             on conflict (thread_id) do update set after_seq = linked_subscriptions.after_seq",
                params![parent, child],
            )
            .map_err(sql)?;
        Ok(rows != 0)
    }

    /// Queues `text` for `parent`. With `whole`, `text` is a long report's start, and its whole text is kept beside
    /// it in the same write.
    pub(crate) fn add_linked_report(
        &self,
        child: &str,
        parent: &str,
        text: &str,
        whole: Option<&str>,
    ) -> Result<Option<i64>> {
        let tx = self.db.unchecked_transaction().map_err(sql)?;
        let rows = tx
            .execute(
                "insert into linked_reports (thread_id, after_seq, text)
             select id, coalesce((select max(seq) from events where thread_id = ?1), 0), ?3
             from threads where id = ?1 and parent_thread_id = ?2",
                params![child, parent, text],
            )
            .map_err(sql)?;
        let id = (rows != 0).then(|| tx.last_insert_rowid());
        if let (Some(id), Some(whole)) = (id, whole) {
            tx.execute(
                "insert into linked_report_texts (thread_id, id, parent_thread_id, text, tests)
                 values (?1, ?2, ?3, ?4, ?5)",
                params![child, id, parent, whole, crate::branch_changes::tests_line(whole)],
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)?;
        Ok(id)
    }

    pub(crate) fn confirm_linked_report(&self, child: &str, id: i64) -> Result<()> {
        self.db
            .execute(
                "delete from linked_reports where thread_id = ?1 and id = ?2",
                params![child, id],
            )
            .map_err(sql)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Sender, WbEvent};

    #[test]
    fn canceled_reverted_and_rewound_parent_messages_do_not_owe_replies() -> Result<()> {
        let store = Store::in_memory()?;
        let reader = store.reader();
        let parent = WbEvent::User {
            text: "Check the build".into(),
            images: vec![],
            from: Some(Sender::Session {
                thread_id: "parent".into(),
                title: "Lead".into(),
            }),
            inbox_ids: vec![],
        };
        for (child, exclusion) in [
            ("cancel", WbEvent::QueueCancel { seq: 1 }),
            ("revert", WbEvent::Revert { turn: 0, files: 0 }),
            (
                "rewind",
                WbEvent::Rewind {
                    before: 1,
                    cursor: None,
                },
            ),
        ] {
            let message = store.append(child, 1, &parent)?;
            assert_eq!(message.seq, 1);
            assert!(reader.has_parent_message(child, "parent", 0, 3)?);
            store.append(child, 2, &exclusion)?;
            assert!(!reader.has_parent_message(child, "parent", 0, 3)?, "{child}");
        }
        Ok(())
    }
}
