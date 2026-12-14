use super::{tests::record, *};

#[test]
fn setup_recovery_keeps_orphans_and_skips_unknown_identities() -> Result<()> {
    let store = Store::in_memory()?;
    for id in ["known", "orphan", "unknown-agent", "unknown-route", "unknown-both"] {
        if id != "orphan" {
            store.insert_thread(&record(id, "s"))?;
        }
        store.append(
            id,
            1,
            &WbEvent::Setup {
                id: id.into(),
                command: "setup".into(),
                status: SetupStatus::Running,
                output: String::new(),
                exit_code: None,
                duration_ms: None,
            },
        )?;
    }
    store
        .db
        .execute_batch(
            "update threads set agent='future' where id in ('unknown-agent','unknown-both');
         update threads set via='future' where id in ('unknown-route','unknown-both');",
        )
        .map_err(sql)?;
    let pending = store.unfinished_setups()?;
    assert_eq!(
        pending.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["known", "orphan"]
    );
    Ok(())
}

#[test]
fn built_in_identities_round_trip() -> Result<()> {
    let store = Store::in_memory()?;
    for agent in SessionAgent::ALL {
        for via in [Via::Nexus, Via::Subscription] {
            let id = format!("{}-{}", agent.as_str(), via.as_str());
            let mut saved = record(&id, "s");
            saved.summary.agent = agent;
            saved.summary.via = via;
            store.insert_thread(&saved)?;
            let read = store.thread(&id)?.expect("built-in").summary;
            assert_eq!((read.agent, read.via), (agent, via));
        }
    }
    assert_eq!(store.threads("s")?.len(), SessionAgent::ALL.len() * 2);
    Ok(())
}

#[test]
fn unknown_rows_are_display_only() -> Result<()> {
    let store = Store::in_memory()?;
    let mut good = record("known", "s");
    good.summary.status = ThreadStatus::Running;
    store.insert_thread(&good)?;
    for (agent, via) in [
        ("future", "nexus"),
        ("claude", "other"),
        ("future", "other"),
        #[cfg(not(feature = "grok"))]
        ("grok", "nexus"),
        #[cfg(not(feature = "opencode"))]
        ("opencode", "subscription"),
    ] {
        let id = format!("{agent}-{via}");
        let mut bad = record(&id, "s");
        bad.summary.status = ThreadStatus::Running;
        bad.summary.parent_thread_id = Some("known".into());
        store.insert_thread(&bad)?;
        store
            .db
            .execute(
                "update threads set agent=?2, via=?3 where id=?1",
                params![id, agent, via],
            )
            .map_err(sql)?;
        store.open_session(&id, &id, 1)?;
        assert!(store.save_thread(&bad).is_err());
        assert!(store.thread(&id).is_err());
        let reader = store.reader();
        assert!(reader.thread(&id).is_err());
        let raw = reader
            .unknown_threads("s")?
            .into_iter()
            .find(|row| row.id == id)
            .expect("raw identity");
        assert_eq!((raw.agent.as_str(), raw.via.as_str()), (agent, via));
    }
    assert!(store.open_sessions()?.is_empty());
    assert_eq!(store.threads("s")?.len(), 1);
    assert_eq!(store.busy_threads()?[0].summary.id, "known");
    assert_eq!(store.busy_threads()?.len(), 1);
    assert!(store.children("known")?.is_empty());
    assert!(store.linked_threads()?.is_empty());
    Ok(())
}

#[test]
fn malformed_identity_isolated_from_search_sync_and_handoff() -> Result<()> {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let path = dir.join("workbench.sqlite3");
    let store = Store::open(&path)?;
    let identity = crate::session_sync::Identity {
        scope: "s".into(),
        user: "u".into(),
    };
    for id in ["parent", "agent", "route", "future", "bad-agent", "bad-route"] {
        let mut saved = record(id, "s");
        saved.summary.orchestration = id == "parent";
        if id != "parent" {
            saved.summary.parent_thread_id = Some("parent".into());
        }
        store.insert_thread(&saved)?;
        store.sync_register(id, &identity)?;
        store.append(
            id,
            1,
            &WbEvent::Text {
                id: "text".into(),
                text: "needle".into(),
                parent: None,
            },
        )?;
    }
    store
        .db
        .execute_batch(
            "update threads set agent=x'ff' where id='agent';
        update threads set via=x'ff' where id='route';
        update threads set agent='unknown' where id='future';
        update threads set agent=CAST(x'80' AS TEXT) where id='bad-agent';
        update threads set via=CAST(x'80' AS TEXT) where id='bad-route';",
        )
        .map_err(sql)?;
    drop(store);
    let store = Store::open(&path)?;
    let reader = store.reader();
    let unknown = reader.unknown_threads("s")?;
    assert_eq!(unknown.len(), 5);
    let by_id = |id: &str| unknown.iter().find(|row| row.id == id).expect("display identity");
    assert_eq!(by_id("bad-agent").agent, "X'80'");
    assert_eq!(by_id("bad-route").via, "X'80'");
    assert_eq!(by_id("future").agent, "unknown");
    assert_eq!(by_id("agent").agent, "X'FF'");
    assert_eq!(reader.threads("s")?.len(), 1);
    let hits = reader.search("s", "needle", 10)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].thread_id, "parent");
    let targets = store.sync_targets(&identity)?;
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].local, "parent");
    for id in ["agent", "route", "future", "bad-agent", "bad-route"] {
        assert!(store.thread(id).is_err());
        assert!(store.sync_target(id)?.is_none());
    }
    let parent = store.thread("parent")?.expect("parent");
    let next = record("next", "s");
    assert!(store.replace_for_handoff(&parent, &next, None)?.is_empty());
    assert_eq!(
        store
            .db
            .query_row(
                "select count(*) from threads where parent_thread_id='parent'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .map_err(sql)?,
        5
    );
    drop(reader);
    drop(store);
    std::fs::remove_dir_all(dir).map_err(sql)
}
