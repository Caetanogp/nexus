use super::*;
use rusqlite::Connection;

const GW: &str = "https://gw.test";

// The test needs a store with the real schema; nothing else holds its lock here.
#[allow(clippy::disallowed_methods)]
fn dirs() -> (tempfile::TempDir, Dirs) {
    let temp = tempfile::tempdir().expect("test setup");
    let dirs = Dirs {
        data: temp.path().join("data"),
        own: temp.path().join("own"),
        settings: Some(temp.path().join("settings")),
    };
    for dir in [&dirs.data, &dirs.own, dirs.settings.as_ref().expect("test setup")] {
        std::fs::create_dir_all(dir).expect("test setup");
    }
    drop(
        nexus_workbench::store::Store::open(&dirs.data.join(nexus_workbench::reader::STORE_FILE)).expect("test setup"),
    );
    (temp, dirs)
}

fn db(dirs: &Dirs) -> Connection {
    Connection::open(dirs.data.join(nexus_workbench::reader::STORE_FILE)).expect("test setup")
}

fn session(dirs: &Dirs, id: &str, org: &str) {
    db(dirs)
        .execute(
            "insert into threads (id, project_id, scope, title, agent, permission_mode, via, status, native_id,
             created_at, updated_at) values (?1, 'p1', ?2, ?1, 'claude', 'default', 'subscription', 'idle', '', 1, 1)",
            [id, &format!("{GW}|{org}")],
        )
        .expect("test setup");
}

fn sessions(dirs: &Dirs, org: &str) -> Vec<String> {
    let db = db(dirs);
    let mut statement = db
        .prepare("select id from threads where scope = ?1 order by id")
        .expect("test setup");
    statement
        .query_map([format!("{GW}|{org}")], |row| row.get(0))
        .expect("test setup")
        .collect::<Result<_, _>>()
        .expect("test setup")
}

fn json(file: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(file).expect("test setup")).expect("test setup")
}

fn rename(from: &str, to: &str) -> Rename {
    Rename {
        gateway: GW.into(),
        from: from.into(),
        to: to.into(),
        person: Some("person-1".into()),
        marker: Some("marker-1".into()),
    }
}

const SECTIONS: &str = r#"{"projects":[{"id":"p1"}],"filed":{"c1":"plain:p1"},
  "sections":[{"id":"default","name":"General"},{"id":"s2","name":"Q4"}]}"#;

#[test]
fn a_rename_keeps_every_session_section_and_draft_visible() {
    let (_temp, dirs) = dirs();
    session(&dirs, "t1", "nexus-xyz");
    session(&dirs, "t2", "nexus-xyz");
    let groups = dirs.own.join(GROUPS_FILE);
    std::fs::write(&groups, format!(r#"{{"nexus-xyz":{SECTIONS}}}"#)).expect("test setup");
    std::fs::write(
        dirs.own.join(MODES_FILE),
        format!(r#"{{"{GW}|person-1|nexus-xyz":"gateway","{GW}|person-1|other":"local"}}"#),
    )
    .expect("test setup");
    std::fs::write(
        dirs.own.join(ACCOUNTS_FILE),
        format!(r#"{{"{GW}|m":"{GW}|person-1|nexus-xyz"}}"#),
    )
    .expect("test setup");
    let draft = |org: &str| {
        let scope = nexus_workbench::composer_drafts::storage_scope(GW, org, Some("marker-1")).expect("test setup");
        dirs.settings
            .as_ref()
            .expect("test setup")
            .join("composer-drafts")
            .join(scope)
    };
    std::fs::create_dir_all(draft("nexus-xyz")).expect("test setup");
    std::fs::write(draft("nexus-xyz").join("drafts.json"), "{}").expect("test setup");

    assert_eq!(
        carry(&dirs, &rename("nexus-xyz", "nexus")),
        Carried {
            shown: true,
            complete: true
        }
    );

    assert_eq!(sessions(&dirs, "nexus"), ["t1", "t2"]);
    assert!(sessions(&dirs, "nexus-xyz").is_empty());
    let all = json(&groups);
    assert_eq!(
        all["nexus"],
        serde_json::from_str::<Value>(SECTIONS).expect("test setup")
    );
    assert!(all.get("nexus-xyz").is_none());
    let modes = json(&dirs.own.join(MODES_FILE));
    assert_eq!(modes[format!("{GW}|person-1|nexus")], "gateway");
    assert_eq!(modes[format!("{GW}|person-1|other")], "local");
    assert_eq!(
        json(&dirs.own.join(ACCOUNTS_FILE))[format!("{GW}|m")],
        format!("{GW}|person-1|nexus")
    );
    assert!(draft("nexus").join("drafts.json").exists());
    assert!(!draft("nexus-xyz").exists());

    // Again: nothing more to move.
    assert_eq!(
        carry(&dirs, &rename("nexus-xyz", "nexus")),
        Carried {
            shown: false,
            complete: true
        }
    );
    assert_eq!(sessions(&dirs, "nexus"), ["t1", "t2"]);
}

#[test]
fn the_new_handles_own_sections_stay_but_a_first_reads_empty_ones_give_way() {
    let (_temp, dirs) = dirs();
    let groups = dirs.own.join(GROUPS_FILE);
    let fresh = r#"{"projects":[],"filed":{},"sections":[{"id":"default","name":"General"}]}"#;
    std::fs::write(&groups, format!(r#"{{"old":{SECTIONS},"new":{fresh}}}"#)).expect("test setup");
    carry(&dirs, &rename("old", "new"));
    assert_eq!(json(&groups)["new"]["sections"][1]["id"], "s2");

    let made = r#"{"projects":[{"id":"mine"}],"filed":{}}"#;
    std::fs::write(&groups, format!(r#"{{"old":{SECTIONS},"new":{made}}}"#)).expect("test setup");
    carry(&dirs, &rename("old", "new"));
    let all = json(&groups);
    assert_eq!(all["new"]["projects"][0]["id"], "mine");
    assert_eq!(all["old"]["projects"][0]["id"], "p1");
}

#[test]
fn the_first_sign_in_lists_other_handles_and_later_ones_use_the_record() {
    let (_temp, dirs) = dirs();
    session(&dirs, "t1", "nexus-xyz");
    session(&dirs, "t2", "globex");
    std::fs::write(dirs.own.join(GROUPS_FILE), r#"{"initech":{},"nexus":{}}"#).expect("test setup");
    remember(&dirs, GW, "ten_globex", "globex").expect("test setup");

    let known = previous(&dirs, GW, "ten_nexus", "nexus");
    assert!(known.first);
    assert_eq!(known.recorded, None);
    // globex is another organization's handle: never asked about, never moved here.
    assert_eq!(known.others, ["initech", "nexus-xyz"]);

    remember(&dirs, GW, "ten_nexus", "nexus").expect("test setup");
    assert_eq!(previous(&dirs, GW, "ten_nexus", "nexus"), Known::default());

    // A later rename this app saw: the record names the old handle, and Gateway is not asked.
    let known = previous(&dirs, GW, "ten_nexus", "nexus-labs");
    assert_eq!(known.recorded.as_deref(), Some("nexus"));
    assert!(!known.first);
    assert!(known.others.is_empty());
}

#[test]
fn two_organizations_never_mix() {
    let (_temp, dirs) = dirs();
    session(&dirs, "a1", "acme");
    session(&dirs, "g1", "globex");
    std::fs::write(
        dirs.own.join(GROUPS_FILE),
        format!(r#"{{"acme":{SECTIONS},"globex":{{}}}}"#),
    )
    .expect("test setup");
    carry(&dirs, &rename("acme", "acme-inc"));
    assert_eq!(sessions(&dirs, "acme-inc"), ["a1"]);
    assert_eq!(sessions(&dirs, "globex"), ["g1"]);
    let all = json(&dirs.own.join(GROUPS_FILE));
    assert!(all.get("globex").is_some());
    assert!(all.get("acme").is_none());
}

#[test]
fn a_part_that_fails_leaves_the_move_incomplete() {
    let (_temp, dirs) = dirs();
    session(&dirs, "t1", "old");
    // A sidebar file that does not read: it stays as it is, and the move is not complete.
    std::fs::write(dirs.own.join(GROUPS_FILE), "{not json").expect("test setup");
    let carried = carry(&dirs, &rename("old", "new"));
    assert!(carried.shown);
    assert!(!carried.complete);
    assert_eq!(
        std::fs::read_to_string(dirs.own.join(GROUPS_FILE)).expect("test setup"),
        "{not json"
    );
}
