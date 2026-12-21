// The marks are a list of ranges; one mark is a one-element list, as the function returns it.
#![allow(clippy::single_range_in_vec_init)]
// Named, not `super::*`: GPUI's prelude has a `test` attribute of its own.
use super::files::{Entry, MentionFiles};
use super::{
    Choice, CodeSession, FILE_LIMIT, FileIndex, Host, Kind, MentionQuery, Pick, PullRequestInfo, file_rows,
    fuzzy_score, insert_token, mention_query, mention_text, name_marks, next_pick, pick_of, pull_request_query,
    rank_files, rank_pull_requests, rank_sessions, request_ref, session_link, session_rows,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn index(paths: &[&str]) -> FileIndex {
    FileIndex::new(Arc::new(paths.iter().map(|path| path.to_string()).collect()))
}

#[test]
fn at_opens_at_a_word_start_only() {
    assert_eq!(
        mention_query("see @src/a", 10),
        Some(MentionQuery {
            query: "src/a".into(),
            start: 4,
            end: 10
        })
    );
    assert_eq!(mention_query("@", 1).map(|at| at.start), Some(0));
    assert_eq!(mention_query("me@acme.test", 12), None);
    assert_eq!(mention_query("@\"my no", 7), None);
    assert_eq!(mention_query("@a b", 4), None);
    // The caret mid-word ends the query there.
    assert_eq!(mention_query("@compo", 3).map(|at| at.query), Some("co".into()));
}

#[test]
fn hash_takes_numbers_and_words() {
    assert_eq!(pull_request_query("fix #12", 7).map(|at| at.query), Some("12".into()));
    assert_eq!(pull_request_query("!login-fix", 10).map(|at| at.start), Some(0));
    assert_eq!(pull_request_query("a#1", 3), None);
    assert_eq!(pull_request_query("#!", 2), None);
    assert_eq!(pull_request_query("# ", 2), None);
}

#[test]
fn picks_read_as_the_nexus_app_writes_them() {
    assert_eq!(mention_text("src/app.ts"), "@src/app.ts");
    assert_eq!(mention_text("docs/my notes.md"), "@\"docs/my notes.md\"");
    assert_eq!(
        session_link("t_1", "Fix [the] login\n(now)"),
        "[Fix the login now](session:t_1)"
    );
    assert_eq!(session_link("t_2", " [] "), "[session](session:t_2)");
    assert_eq!(request_ref(Host::GitHub, 12), "#12");
    assert_eq!(request_ref(Host::GitLab, 12), "!12");
    let at = mention_query("look @co now", 8).unwrap();
    assert_eq!(
        insert_token("look @co now", &at, "@composer.rs"),
        ("look @composer.rs now".into(), 18)
    );
    let at = mention_query("@co", 3).unwrap();
    assert_eq!(insert_token("@co", &at, "#1"), ("#1 ".into(), 3));
}

#[test]
fn names_beat_paths_and_paths_beat_scattered_letters() {
    let files = index(&[
        "src/workspace/composer.rs",
        "src/composer/mod.rs",
        "composer.rs",
        "docs/my-composer-notes.md",
        "src/code/mention_picker.rs",
        "src/main.rs",
    ]);
    assert_eq!(
        rank_files(&files, "composer.rs", 10),
        ["composer.rs", "src/workspace/composer.rs", "src/composer/mod.rs"]
    );
    assert_eq!(
        rank_files(&files, "comp", 10),
        [
            "composer.rs",
            "src/workspace/composer.rs",
            "docs/my-composer-notes.md",
            "src/composer/mod.rs",
            "src/code/mention_picker.rs"
        ]
    );
    // No path holds "mepi" as typed; the fuzzy tier finds "mention_picker".
    assert_eq!(rank_files(&files, "mepi", 10), ["src/code/mention_picker.rs"]);
    // Case aside.
    assert_eq!(rank_files(&files, "MAIN", 10), ["src/main.rs"]);
}

#[test]
fn nothing_typed_lists_the_top_of_the_folder_and_caps() {
    let files = index(&["b/deep/x.rs", "z.rs", "a/y.rs", "a.rs"]);
    assert_eq!(rank_files(&files, "", 3), ["a.rs", "z.rs", "a/y.rs"]);
}

#[test]
fn fuzzy_prefers_word_starts() {
    let starts = fuzzy_score("src/new_code.rs", "nc").unwrap();
    let middle = fuzzy_score("src/financial.rs", "nc").unwrap();
    assert!(starts > middle, "{starts} vs {middle}");
    assert_eq!(fuzzy_score("abc", "x"), None);
    // A capital after a small letter starts a word too.
    assert!(fuzzy_score("MentionMenu.tsx", "mm").unwrap() > fuzzy_score("mammoth.tsx", "mm").unwrap());
}

#[test]
fn a_big_folder_ranks_fast() {
    let paths: Vec<String> = (0..25_000)
        .map(|ix| format!("crates/part{}/src/module_{ix}/file_{}.rs", ix % 97, ix % 1013))
        .collect();
    let files = FileIndex::new(Arc::new(paths));
    let started = Instant::now();
    for query in ["", "f", "file_1", "mod5fil", "zzz"] {
        assert!(rank_files(&files, query, FILE_LIMIT).len() <= FILE_LIMIT);
    }
    // Generous for debug builds on a busy CI machine; a release build takes a few milliseconds each.
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

fn session(id: &str, title: &str, updated_at: i64, archived: bool) -> CodeSession {
    CodeSession {
        profile_name: None,
        saved_provider: false,
        id: id.into(),
        linked: None,
        title: title.into(),
        name: None,
        status: nexus_desktop_models::code_sessions::Status::Idle,
        updated_at,
        created_at: 0,
        acted_at: 0,
        agent: nexus_workbench::event::SessionAgent::Claude,
        model: None,
        mode: nexus_workbench::event::PermissionMode::Auto,
        effort: None,
        fast: false,
        pinned: false,
        branch: None,
        snoozed_until: None,
        settled: false,
        archived,
        machine: None,
        limited: None,
        interrupted: false,
        live: false,
        started_mode: None,
        parent: None,
        background: false,
        background_busy: false,
        background_work: vec![],
        background_total: 0,
        wake: None,
        waits_on: vec![],
        source: None,
        has_worktree: false,
        side_chat: false,
        side_chats: Vec::new(),
        compact: false,
        orchestration: false,
        at_depth_limit: false,
        handoff_from: None,
        agent_started: false,
        crew: Default::default(),
        start_choices: Vec::new(),
        action_requests: Vec::new(),
        project_id: "p".into(),
        pull_request: None,
        review: false,
        cost_usd: 0.0,
        context: None,
        pending: None,
        account: None,
        connection: None,
        native_commands: None,
        via: nexus_workbench::event::Via::Nexus,
        activity: nexus_workbench::attention::Activity {
            status: nexus_workbench::event::ThreadStatus::Idle,
            updated_at,
            listed_at: None,
        },
    }
}

#[test]
fn sessions_rank_by_title_then_recency() {
    let sessions = [
        session("a", "Fix the login", 1, false),
        session("b", "Login page polish", 2, false),
        session("c", "Relogin flow", 3, false),
        session("d", "Login old", 9, true),
        session("e", "Me", 10, false),
    ];
    let ids = |list: Vec<&CodeSession>| list.into_iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(rank_sessions(&sessions, "login", Some("e"))), ["b", "a", "c"]);
    // Nothing typed: the three last worked in, never this one or an archived one.
    assert_eq!(ids(rank_sessions(&sessions, "", Some("e"))), ["c", "b", "a"]);
}

#[test]
fn pull_requests_match_numbers_by_start_and_words_anywhere() {
    let pr = |number, title: &str, head: &str| PullRequestInfo {
        number,
        title: title.into(),
        url: String::new(),
        author: String::new(),
        head: head.into(),
        base: "main".into(),
        host: Host::GitHub,
    };
    let prs = [
        pr(123, "Fix login", "fix/login"),
        pr(12, "Docs", "docs"),
        pr(45, "Speed", "perf/12"),
    ];
    let numbers = |q| {
        rank_pull_requests(&prs, q)
            .into_iter()
            .map(|pr| pr.number)
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers("12"), [123, 12]);
    assert_eq!(numbers("perf"), [45]);
    assert_eq!(numbers(""), [123, 12, 45]);
}

fn mention_files(paths: &[&str]) -> MentionFiles {
    MentionFiles::new(Arc::new(paths.iter().map(|path| path.to_string()).collect()))
}

#[test]
fn folders_rank_with_files_by_the_same_score() {
    let files = mention_files(&[
        "apps/desktop/src/workspace/composer.rs",
        "apps/desktop/src/workspace/mention.rs",
        "apps/desktop/src/ui/workspace.rs",
        "crates/nexus-workbench/src/lib.rs",
    ]);
    assert_eq!(
        files.rank("work", 3),
        [
            // Both names start with "work": the shallower path first.
            Entry::Folder("apps/desktop/src/workspace/".into(), 2),
            Entry::File("apps/desktop/src/ui/workspace.rs".into()),
            // The name contains it.
            Entry::Folder("crates/nexus-workbench/".into(), 1),
        ]
    );
    assert_eq!(files.count("apps/"), 3);
}

#[test]
fn a_folder_and_a_slash_list_what_it_holds() {
    let files = mention_files(&["src/b.rs", "src/A/x.rs", "src/a.rs", "top.rs"]);
    assert_eq!(files.folder("SRC/"), Some("src/"));
    assert_eq!(files.folder("src"), None);
    assert_eq!(
        files.children("src/", 10),
        [
            Entry::Folder("src/A/".into(), 1),
            Entry::File("src/a.rs".into()),
            Entry::File("src/b.rs".into()),
        ]
    );
    let rows = file_rows(Some(&files), "src/", "repo");
    assert_eq!(rows[0].name, "This folder");
    assert_eq!((rows[0].end.as_str(), rows[0].token.as_str()), ("3 files", "@src/"));
    assert_eq!(rows[1].name, "A/");
    assert_eq!(rows[1].open.as_deref(), Some("@src/A/"));
}

#[test]
fn files_being_read_stand_still_and_no_match_says_so() {
    let loading = file_rows(None, "x", "repo");
    assert!(loading.iter().all(|row| row.kind == Kind::Loading) && !loading.is_empty());
    let files = mention_files(&["a.rs"]);
    let none = file_rows(Some(&files), "zzq", "repo");
    assert_eq!(none.len(), 1);
    assert_eq!(none[0].kind, Kind::Note);
    assert!(none[0].name.contains("“zzq” in repo"));
    // Nothing typed and nothing there: no note.
    assert!(file_rows(Some(&mention_files(&[])), "", "repo").is_empty());
}

#[test]
fn tab_opens_a_folder_and_enter_inserts_it() {
    let folder = file_rows(Some(&mention_files(&["src/a.rs"])), "sr", "repo")
        .into_iter()
        .find(|row| row.kind == Kind::Folder)
        .unwrap();
    assert_eq!(pick_of(&folder, true), Some(Pick::Open("@src/".into())));
    assert_eq!(pick_of(&folder, false), Some(Pick::Insert("@src/".into())));
    // A folder with a space is quoted, which is not a query: Tab inserts it.
    let spaced = file_rows(Some(&mention_files(&["my notes/a.md"])), "my", "repo")
        .into_iter()
        .find(|row| row.kind == Kind::Folder)
        .unwrap();
    assert_eq!(pick_of(&spaced, true), Some(Pick::Insert("@\"my notes/\"".into())));
    let note = file_rows(Some(&mention_files(&[])), "zz", "repo").remove(0);
    assert_eq!(pick_of(&note, false), None);
}

#[test]
fn moving_passes_over_notes_and_placeholders() {
    let rows: Vec<Choice> = [Kind::Session, Kind::Loading, Kind::Loading, Kind::File]
        .into_iter()
        .map(|kind| Choice::row(kind, "row"))
        .collect();
    assert_eq!(next_pick(&rows, 0, true), 3);
    assert_eq!(next_pick(&rows, 3, true), 0);
    assert_eq!(next_pick(&rows, 0, false), 3);
}

#[test]
fn the_typed_word_is_marked_in_the_name() {
    assert_eq!(name_marks("workspace/", "work"), [0..4]);
    assert_eq!(name_marks("nexus-workbench/", "crates/WORK"), [6..10]);
    assert!(name_marks("composer.rs", "").is_empty());
    assert!(name_marks("composer.rs", "zz").is_empty());
}

#[test]
fn session_rows_say_state_project_and_age() {
    let older = session("a", "Fix the login", 0, false);
    let rows = session_rows(&[(&older, "nexus-web")], "fix", None, 5 * 60_000);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].hint.as_str(), rows[0].end.as_str()), ("nexus-web", "5m"));
    assert_eq!(rows[0].status, Some(nexus_desktop_models::code_sessions::Status::Idle));
    assert_eq!(rows[0].token, "[Fix the login](session:a)");
}
