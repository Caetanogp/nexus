use super::{custom::*, tests::record, *};
use crate::session_sync::Identity;
use uuid::Uuid;

fn history(scope: &str, installation: u128, user: u128) -> Result<HistoryScope> {
    HistoryScope::new(scope, Uuid::from_u128(installation), Uuid::from_u128(user))
}

struct FixtureThread {
    scope: HistoryScope,
    profile: String,
    id: String,
    title: String,
    status: ThreadStatus,
}
fn thread(scope: HistoryScope, profile: &str, title: &str, status: ThreadStatus) -> FixtureThread {
    FixtureThread {
        scope,
        profile: profile.into(),
        id: Uuid::now_v7().to_string(),
        title: title.into(),
        status,
    }
}

fn text(value: &str) -> WbEvent {
    WbEvent::Text {
        id: "message".into(),
        text: value.into(),
        parent: None,
    }
}

fn insert(store: &Store, row: &FixtureThread) -> Result<()> {
    store
        .db
        .execute(
            "insert into custom_threads(id,scope,installation,owner,profile,revision,native_id,project_id,title,status,run_token,created_at,updated_at)
         values(?1,?2,?3,?4,?5,'r1','same','p',?6,?7,?8,1,1)",
            params![
                row.id,
                row.scope.workbench,
                row.scope.installation.as_bytes(),
                row.scope.user.as_bytes(),
                row.profile,
                row.title,
                row.status.as_str(),
                Uuid::nil().as_bytes()
            ],
        )
        .map_err(sql)?;
    assert_eq!(
        store.append_custom(&row.scope, &row.id, Uuid::nil(), 1, &text(&row.title), row.status)?,
        1
    );
    Ok(())
}

fn unchanged(store: &Store, row: &FixtureThread) -> Result<()> {
    let saved = store.custom_thread(&row.scope, &row.id)?;
    assert_eq!(saved.title, row.title);
    assert_eq!(saved.status, CustomThreadStatus::Known(row.status));
    let events = store.custom_events(&row.scope, &row.id)?;
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].seq, events[0].at), (Some(1), Some(1)));
    assert_eq!(events[0].body, CustomEventBody::Event(Box::new(text(&row.title))));
    Ok(())
}

#[test]
fn latest_custom_events_are_bounded_ordered_and_scoped() -> Result<()> {
    let store = Store::in_memory()?;
    let row = thread(history("org", 1, 1)?, "one", "current", ThreadStatus::Idle);
    insert(&store, &row)?;
    for seq in 2..=4 {
        store.append_custom(&row.scope, &row.id, Uuid::nil(), seq, &text("reply"), row.status)?;
    }
    let recent = store.latest_custom_events(&row.scope, &row.id, 2)?;
    assert_eq!(
        recent.iter().map(|event| event.seq).collect::<Vec<_>>(),
        [Some(3), Some(4)]
    );
    assert!(
        recent
            .iter()
            .all(|event| matches!(event.body, CustomEventBody::Event(_)))
    );
    assert!(store.latest_custom_events(&history("org", 1, 2)?, &row.id, 2).is_err());
    assert!(store.latest_custom_events(&row.scope, &row.id, 0)?.is_empty());
    Ok(())
}

#[test]
fn custom_order_records_the_persons_send_without_using_agent_activity() -> Result<()> {
    let store = Store::in_memory()?;
    let row = thread(history("org", 1, 1)?, "one", "current", ThreadStatus::Idle);
    insert(&store, &row)?;
    assert!(store.custom_thread(&row.scope, &row.id)?.acted_at.is_none());
    let other = history("org", 1, 2)?;
    assert!(store.custom_send_recorded(&other, &row.id, 20).is_err());

    store.custom_send_recorded(&row.scope, &row.id, 10)?;
    store.append_custom(&row.scope, &row.id, Uuid::nil(), 30, &text("agent output"), row.status)?;
    store.custom_send_recorded(&row.scope, &row.id, 5)?;
    let saved = store.custom_thread(&row.scope, &row.id)?;
    assert_eq!((saved.acted_at, saved.updated_at), (Some(10), 30));
    Ok(())
}

#[test]
fn custom_thread_lookup_requires_the_current_claim() -> Result<()> {
    let store = Store::in_memory()?;
    let row = thread(history("org", 1, 1)?, "one", "current", ThreadStatus::Idle);
    insert(&store, &row)?;
    let original = Uuid::nil();
    let replacement = Uuid::new_v4();
    let scope = &row.scope;
    let id = &row.id;

    assert_eq!(store.custom_thread_matching_run(scope, id, original)?.title, row.title);
    assert_eq!(
        store
            .custom_thread_matching_run(scope, id, replacement)
            .expect_err("a different claim must not read the row"),
        "Unknown custom session."
    );
    store.end_custom_run(scope, id, original, RunEnd::ProcessExited)?;
    assert_eq!(
        store
            .custom_thread_matching_run(scope, id, original)
            .expect_err("releasing the claim must remove access"),
        "Unknown custom session."
    );
    store.claim_custom_resume(scope, id, replacement, |_| Ok(()))?;
    assert_eq!(
        store
            .custom_thread_matching_run(scope, id, original)
            .expect_err("the last claimant must not read the resumed run"),
        "Unknown custom session."
    );
    assert_eq!(
        store.custom_thread_matching_run(scope, id, replacement)?.title,
        row.title
    );
    Ok(())
}

#[test]
fn history_requires_a_trusted_account_and_installation() -> Result<()> {
    assert!(history(" ", 1, 1).is_err());
    assert!(history("org", 0, 1).is_err());
    assert!(history("org", 1, 0).is_err());
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let path = dir.join("workbench.sqlite3");
    let store = Store::open(&path)?;
    let rows = [
        thread(history("org", 1, 1)?, "one", "first", ThreadStatus::Running),
        thread(history("org", 1, 2)?, "one", "second", ThreadStatus::Approval),
        thread(
            history("org", 2, 1)?,
            "one",
            "another installation",
            ThreadStatus::Starting,
        ),
        thread(history("other", 1, 1)?, "one", "another org", ThreadStatus::Idle),
        thread(history("org", 1, 1)?, "two", "another profile", ThreadStatus::Idle),
    ];
    insert(&store, &rows[0])?;
    let other = &rows[1];
    let first = &rows[0];
    assert!(store.custom_threads(&other.scope)?.is_empty());
    assert!(store.custom_events(&other.scope, &first.id).is_err());
    assert!(
        store
            .append_custom(
                &other.scope,
                &first.id,
                Uuid::nil(),
                2,
                &text("wrong user"),
                ThreadStatus::Error
            )
            .is_err()
    );
    assert!(store.delete_custom(&other.scope, &first.id).is_err());
    for row in &rows[1..] {
        insert(&store, row)?;
    }
    drop(store);
    let store = Store::open(&path)?;
    for row in &rows {
        unchanged(&store, row)?;
    }
    assert_eq!(store.custom_threads(&other.scope)?.len(), 1);
    assert_eq!(store.custom_threads(&first.scope)?.len(), 2);
    assert_eq!(
        store.append_custom(
            &first.scope,
            &first.id,
            Uuid::nil(),
            2,
            &text("first only"),
            ThreadStatus::Idle
        )?,
        2
    );
    unchanged(&store, &rows[1])?;
    store.end_custom_run(&first.scope, &first.id, Uuid::nil(), RunEnd::ProcessExited)?;
    store.delete_custom(&first.scope, &first.id)?;
    drop(store);
    let store = Store::open(&path)?;
    assert!(store.custom_events(&first.scope, &first.id).is_err());
    for row in &rows[1..] {
        unchanged(&store, row)?;
    }
    assert_eq!(
        store
            .db
            .query_row("select count(*) from custom_events", [], |r| r.get::<_, i64>(0))
            .map_err(sql)?,
        4
    );
    drop(store);
    std::fs::remove_dir_all(dir).map_err(sql)
}

fn legacy_ids(db: &Connection, query: &str) -> Result<Vec<String>> {
    let mut ids = db
        .prepare(query)
        .map_err(sql)?
        .query_map([], |row| row.get(0))
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    ids.sort();
    Ok(ids)
}

#[test]
fn old_readers_cannot_find_custom_history() -> Result<()> {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let path = dir.join("workbench.sqlite3");
    let store = Store::open(&path)?;
    let identity = Identity {
        scope: "s".into(),
        user: "u".into(),
    };
    let mut rows = Vec::new();
    for status in [ThreadStatus::Starting, ThreadStatus::Running, ThreadStatus::Approval] {
        let id = status.as_str();
        let row = thread(history("s", 1, 1)?, id, id, status);
        insert(&store, &row)?;
        rows.push(row);
        let mut builtin = record(id, "s");
        builtin.summary.status = status;
        store.insert_thread(&builtin)?;
        store.sync_register(id, &identity)?;
        store.append(id, 1, &text("builtincontrol"))?;
    }
    let custom_id = store
        .db
        .query_row("select id from custom_threads limit 1", [], |row| {
            row.get::<_, String>(0)
        })
        .map_err(sql)?;
    store.sync_register(&custom_id, &identity)?;
    assert!(store.sync_target(&custom_id)?.is_none());
    drop(store);

    // A bare connection has none of the current reader's temporary views or identity filters.
    let old = Connection::open(&path).map_err(sql)?;
    let expected = ["approval", "running", "starting"];
    assert_eq!(
        legacy_ids(&old, "select id from threads where scope='s' order by updated_at desc")?,
        expected
    );
    let busy = legacy_ids(
        &old,
        "select id from threads where status in ('starting','running','approval')",
    )?;
    assert_eq!(busy, expected);
    assert_eq!(legacy_ids(&old, "select thread_id from events")?, expected);
    assert_eq!(
        legacy_ids(&old, "select thread_id from session_sync_threads")?,
        expected
    );
    assert!(legacy_ids(&old, "select thread_id from cli_transcripts")?.is_empty());
    let search = "
with best as (
  select f.rowid as hit, t.updated_at as updated_at,
         row_number() over (partition by f.thread_id order by f.rank) as place
  from events_fts f join threads t on t.id = f.thread_id
  where events_fts match ?2 and t.scope in (?1, ?4)
)
select f.thread_id, f.seq, snippet(events_fts, 0, char(2), char(3), '…', 48), t.updated_at
from events_fts f join threads t on t.id = f.thread_id
where events_fts match ?2 and f.rowid in (select hit from best where place = 1 order by updated_at desc limit ?3)
order by t.updated_at desc
";
    let mut found = old
        .prepare(search)
        .map_err(sql)?
        .query_map(params!["s", "builtincontrol", 10, "s"], |row| row.get::<_, String>(0))
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)?;
    found.sort();
    assert_eq!(found, expected);
    assert_eq!(legacy_ids(&old, "select thread_id from events_fts")?, expected);
    for id in busy {
        let notice = WbEvent::notice("Nexus closed while this session was working.");
        old.execute(
            "insert into events(thread_id,seq,at,body)
            values(?1,coalesce((select max(seq) from events where thread_id=?1),0)+1,?2,?3)",
            params![id, 2, serde_json::to_string(&notice).map_err(sql)?],
        )
        .map_err(sql)?;
        assert_eq!(
            old.execute("update threads set status='interrupted',listed_at=2 where id=?1", [id])
                .map_err(sql)?,
            1
        );
    }
    let pending="select thread_id from (
        select s.thread_id,s.sync_id,s.last_attempt from session_sync_threads s
        where s.scope='s' and s.owner='u' and (exists (select 1 from events e where e.thread_id=s.thread_id and e.seq>s.confirmed)
        or exists (select 1 from session_sync_outbox o where o.thread_id=s.thread_id))
        union all select thread_id,sync_id,last_attempt from session_sync_deletions where scope='s' and owner='u')
        order by last_attempt,sync_id";
    assert_eq!(legacy_ids(&old, pending)?, expected);
    drop(old);

    let store = Store::open(&path)?;
    assert!(store.busy_threads()?.is_empty());
    for id in expected {
        assert_eq!(
            store.thread(id)?.expect("built-in").summary.status,
            ThreadStatus::Interrupted
        );
        assert_eq!(store.events_after(id, 0)?.len(), 2);
    }
    for row in &rows {
        unchanged(&store, row)?;
    }
    let priced = WbEvent::TurnEnd {
        turn_id: "t".into(),
        status: crate::event::TurnStatus::Completed,
        cost_usd: Some(0.1),
        duration_ms: 1,
        error: None,
        cursor: None,
    };
    assert!(
        store
            .append_custom(&rows[1].scope, &rows[1].id, Uuid::nil(), 2, &priced, ThreadStatus::Idle)
            .is_err()
    );
    drop(store);
    std::fs::remove_dir_all(dir).map_err(sql)
}

#[test]
fn previous_custom_rows_survive_the_startup_schema_upgrade() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("workbench.sqlite3");
    let owner = history("org", 1, 2)?;
    let row = thread(owner.clone(), "old-profile", "Saved", ThreadStatus::Idle);
    let store = Store::open(&path)?;
    store
        .db
        .execute_batch("drop table custom_threads; drop table custom_events;")
        .map_err(sql)?;
    let previous = super::custom::SCHEMA.replace("native_id text check", "native_id text not null check");
    store.db.execute_batch(&previous).map_err(sql)?;
    insert(&store, &row)?;
    drop(store);

    let store = Store::open(&path)?;
    unchanged(&store, &row)?;
    let saved = store.custom_thread(&owner, &row.id)?;
    assert_eq!(saved.native_id.as_deref(), Some("same"));
    assert_eq!(saved.revision, "r1");
    let nullable = store
        .db
        .query_row(
            "select not \"notnull\" from pragma_table_info('custom_threads') where name='native_id'",
            [],
            |r| r.get::<_, bool>(0),
        )
        .map_err(sql)?;
    assert!(nullable);
    Ok(())
}

#[test]
fn nullable_schema_gains_run_claims_and_current_schema_opens_without_a_write_lock() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("workbench.sqlite3");
    let owner = history("org", 1, 2)?;
    let row = thread(owner.clone(), "old-profile", "Saved", ThreadStatus::Idle);
    let store = Store::open(&path)?;
    insert(&store, &row)?;
    store
        .db
        .execute_batch("alter table custom_threads drop column run_token;")
        .map_err(sql)?;
    drop(store);

    let store = Store::open(&path)?;
    unchanged(&store, &row)?;
    let concurrent = Connection::open(&path).map_err(sql)?;
    concurrent.busy_timeout(std::time::Duration::ZERO).map_err(sql)?;
    let tx = rusqlite::Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate).map_err(sql)?;
    super::custom::initialize(&concurrent)?;
    tx.rollback().map_err(sql)?;
    Ok(())
}

#[test]
fn previous_custom_schema_gains_session_details() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("workbench.sqlite3");
    let scope = history("org", 1, 2)?;
    let id = Uuid::now_v7().to_string();
    let event_at = crate::now_ms() + 1_000;
    let old = Connection::open(&path).map_err(sql)?;
    old.execute_batch(
        "create table custom_threads (
            id text primary key not null, scope text not null, installation blob not null, owner blob not null,
            profile text not null, revision text not null, native_id text, project_id text not null,
            title text not null, status text not null, run_token blob,
            unique(scope,installation,owner,profile,native_id)
         );
         create table custom_events (
            thread_id text not null, seq integer not null, at integer not null, body text not null,
            primary key(thread_id,seq)
         );",
    )
    .map_err(sql)?;
    old.execute(
        "insert into custom_threads values (?1,'org',?2,?3,'profile','revision','native','project','Saved','idle',null)",
        params![id, scope.installation.as_bytes(), scope.user.as_bytes()],
    )
    .map_err(sql)?;
    let message = text("from the old database");
    old.execute(
        "insert into custom_events values (?1,1,?2,?3)",
        params![id, event_at, serde_json::to_string(&message).map_err(sql)?],
    )
    .map_err(sql)?;
    drop(old);

    let store = Store::open(&path)?;
    let saved = store.custom_thread(&scope, &id)?;
    assert_eq!(saved.title, "Saved");
    assert!(saved.created_at > 0 && saved.created_at < event_at);
    assert_eq!(saved.updated_at, event_at);
    assert!(!saved.archived && !saved.pinned && saved.name.is_none());
    assert_eq!(
        store.custom_events(&scope, &id)?[0].body,
        CustomEventBody::Event(Box::new(message))
    );

    store.update_custom_details(&scope, &id, Some(true), None, None, None)?;
    store.update_custom_details(&scope, &id, None, Some(true), None, None)?;
    store.update_custom_details(&scope, &id, None, None, Some(Some("saved")), None)?;
    drop(store);
    let store = Store::open(&path)?;
    let saved = store.custom_thread(&scope, &id)?;
    assert!(saved.archived && saved.pinned);
    assert_eq!(saved.name.as_deref(), Some("saved"));
    Ok(())
}

#[test]
fn reopening_backfills_threads_added_by_an_older_writer() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("workbench.sqlite3");
    drop(Store::open(&path)?);

    let scope = history("org", 1, 2)?;
    let id = Uuid::now_v7().to_string();
    let old = Connection::open(&path).map_err(sql)?;
    old.execute(
        "insert into custom_threads(id,scope,installation,owner,profile,revision,project_id,title,status)
         values (?1,'org',?2,?3,'profile','revision','project','No events yet','starting')",
        params![id, scope.installation.as_bytes(), scope.user.as_bytes()],
    )
    .map_err(sql)?;
    drop(old);

    let store = Store::open(&path)?;
    let saved = store.custom_thread(&scope, &id)?;
    assert!(saved.created_at > 0);
    assert_eq!(saved.updated_at, saved.created_at);
    Ok(())
}

#[test]
fn archiving_moves_activity_time_and_pin_and_name_preserve_it() -> Result<()> {
    let store = Store::in_memory()?;
    let row = thread(history("org", 1, 2)?, "profile", "Saved", ThreadStatus::Idle);
    insert(&store, &row)?;
    let initial = store.custom_thread(&row.scope, &row.id)?.updated_at;
    let before_archive = crate::now_ms();
    assert!(initial < before_archive);
    store.update_custom_details(&row.scope, &row.id, Some(true), None, None, None)?;
    let archived = store.custom_thread(&row.scope, &row.id)?;
    assert!(archived.archived);
    assert!((before_archive..=crate::now_ms()).contains(&archived.updated_at));

    store.update_custom_details(&row.scope, &row.id, None, Some(true), None, None)?;
    store.update_custom_details(&row.scope, &row.id, None, None, Some(Some("saved")), None)?;
    assert_eq!(
        store.custom_thread(&row.scope, &row.id)?.updated_at,
        archived.updated_at
    );
    Ok(())
}

#[test]
fn session_details_require_every_scope_field() -> Result<()> {
    let store = Store::in_memory()?;
    let row = thread(history("org", 1, 2)?, "profile", "Saved", ThreadStatus::Idle);
    insert(&store, &row)?;

    for wrong in [
        history("other-org", 1, 2)?,
        history("org", 3, 2)?,
        history("org", 1, 3)?,
    ] {
        assert!(
            store
                .update_custom_details(&wrong, &row.id, Some(true), None, None, None)
                .is_err()
        );
        assert!(
            store
                .update_custom_details(&wrong, &row.id, None, Some(true), None, None)
                .is_err()
        );
        assert!(
            store
                .update_custom_details(&wrong, &row.id, None, None, Some(Some("wrong-owner")), None)
                .is_err()
        );
    }
    let saved = store.custom_thread(&row.scope, &row.id)?;
    assert!(!saved.archived && !saved.pinned && saved.name.is_none());
    Ok(())
}

#[test]
fn names_are_validated_and_unique_within_custom_history() -> Result<()> {
    let store = Store::in_memory()?;
    let first = thread(history("org", 1, 2)?, "profile", "First", ThreadStatus::Idle);
    let second = thread(history("other-org", 1, 2)?, "profile", "Second", ThreadStatus::Idle);
    insert(&store, &first)?;
    insert(&store, &second)?;
    let mut builtin = record("builtin", "org");
    builtin.summary.name = Some("Build".into());
    store.insert_thread(&builtin)?;

    assert!(
        store
            .update_custom_details(&first.scope, &first.id, None, None, Some(Some(" Build ")), None)
            .is_err()
    );
    store.update_custom_details(&first.scope, &first.id, None, None, Some(Some("Build")), None)?;
    assert!(
        store
            .update_custom_details(&second.scope, &second.id, None, None, Some(Some("build")), None)
            .is_err()
    );
    assert!(store.custom_thread(&second.scope, &second.id)?.name.is_none());
    store.update_custom_details(&first.scope, &first.id, None, None, Some(None), None)?;
    store.update_custom_details(&second.scope, &second.id, None, None, Some(Some("build")), None)?;
    Ok(())
}

#[test]
fn independent_store_connections_compete_for_one_resume_claim() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("history.db");
    let store = Store::open(&path)?;
    let row = thread(history("org", 1, 1)?, "profile", "Saved", ThreadStatus::Idle);
    insert(&store, &row)?;
    store.end_custom_run(&row.scope, &row.id, Uuid::nil(), RunEnd::ProcessExited)?;
    let race = std::sync::Barrier::new(2);
    let compete = |connection: Store| -> Result<Uuid> {
        let token = Uuid::new_v4();
        race.wait();
        connection.claim_custom_resume(&row.scope, &row.id, token, |saved| {
            assert_eq!(saved.native_id.as_deref(), Some("same"));
            Ok(token)
        })
    };
    // Open both write connections before either makes its claim.
    let first = Store::open(&path)?;
    let second = Store::open(&path)?;
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| compete(first));
        let right = scope.spawn(|| compete(second));
        (
            left.join().expect("join the competing claim"),
            right.join().expect("join the competing claim"),
        )
    });
    let winner = match (left, right) {
        (Ok(winner), Err(_)) | (Err(_), Ok(winner)) => winner,
        result => panic!("expected one claim, got {result:?}"),
    };
    assert!(
        store
            .end_custom_run(&row.scope, &row.id, Uuid::nil(), RunEnd::ProcessExited)
            .is_err()
    );
    store.bind_custom_native(&row.scope, &row.id, winner, "same")?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let events = [text("late cleanup")];
        assert!(
            store
                .finish_custom_with_events(
                    &row.scope,
                    &row.id,
                    Uuid::nil(),
                    RunEnd::ProcessExited,
                    2,
                    CustomExitEvents {
                        dispatched: None,
                        events: &events
                    },
                )
                .is_err()
        );
        unchanged(&store, &row)?;
        let invalid = [text("rolled back"), WbEvent::TurnStart { turn_id: "late".into() }];
        assert!(
            store
                .finish_custom_with_events(
                    &row.scope,
                    &row.id,
                    winner,
                    RunEnd::ProcessExited,
                    2,
                    CustomExitEvents {
                        dispatched: None,
                        events: &invalid
                    },
                )
                .is_err()
        );
        let reopened = Store::open(&path)?;
        unchanged(&reopened, &row)?;
        assert_eq!(
            reopened.append_custom(&row.scope, &row.id, winner, 2, &text("winning run"), ThreadStatus::Idle)?,
            2
        );
    }
    store.end_custom_run(&row.scope, &row.id, winner, RunEnd::ProcessExited)
}

#[test]
fn built_in_zero_cost_survives_reopen_alongside_custom_history() -> Result<()> {
    use crate::event::TurnStatus;

    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("history.db");
    let store = Store::open(&path)?;
    let saved = thread(history("org", 1, 1)?, "profile", "Custom", ThreadStatus::Idle);
    insert(&store, &saved)?;
    let builtin = record("builtin", "org");
    store.insert_thread(&builtin)?;
    store.append(
        "builtin",
        1,
        &WbEvent::TurnEnd {
            turn_id: "turn".into(),
            status: TurnStatus::Completed,
            cost_usd: Some(0.0),
            duration_ms: 1,
            error: None,
            cursor: None,
        },
    )?;
    drop(store);
    let reopened = Store::open(&path)?;
    let events = reopened.events_after("builtin", 0)?;
    assert!(matches!(
        events[0].event,
        WbEvent::TurnEnd {
            cost_usd: Some(0.0),
            ..
        }
    ));
    unchanged(&reopened, &saved)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn shutdown_commits_ordered_events_and_releases_the_claim() -> Result<()> {
    let dir = tempfile::tempdir().map_err(sql)?;
    let path = dir.path().join("history.db");
    let store = Store::open(&path)?;
    let row = thread(history("org", 1, 1)?, "profile", "Saved", ThreadStatus::Running);
    insert(&store, &row)?;
    let events = [
        text("final text"),
        WbEvent::TurnEnd {
            turn_id: "t".into(),
            status: crate::event::TurnStatus::Interrupted,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        },
    ];
    let seq = store.finish_custom_with_events(
        &row.scope,
        &row.id,
        Uuid::nil(),
        RunEnd::ProcessExited,
        2,
        CustomExitEvents {
            dispatched: None,
            events: &events,
        },
    )?;
    assert_eq!(seq, [2, 3]);
    drop(store);

    let reopened = Store::open(&path)?;
    let saved = reopened.custom_thread(&row.scope, &row.id)?;
    assert_eq!(saved.status, CustomThreadStatus::Known(ThreadStatus::Interrupted));
    assert_eq!(saved.updated_at, 2);
    let history = reopened.custom_events(&row.scope, &row.id)?;
    assert_eq!(history.len(), 3);
    for ((entry, expected), sequence) in history[1..].iter().zip(events).zip(seq) {
        assert_eq!((entry.seq, entry.at), (Some(sequence), Some(2)));
        assert_eq!(entry.body, CustomEventBody::Event(Box::new(expected)));
    }
    reopened.claim_custom_resume(&row.scope, &row.id, Uuid::new_v4(), |_| Ok(()))
}
