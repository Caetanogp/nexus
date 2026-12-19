use super::*;

fn tool(name: &str, summary: &str) -> Block {
    Block::Tool {
        call_id: format!("{name}:{summary}"),
        name: name.into(),
        summary: summary.into(),
        error: None,
        edit: None,
        images: Vec::new(),
        call: Default::default(),
    }
}

#[test]
fn the_now_line_names_the_call_still_waiting_on_its_result() {
    let mut running = tool("Bash", "cargo bench --bench replay");
    assert_eq!(
        now_doing(std::slice::from_ref(&running)),
        Some(("Running", "cargo bench --bench replay".into()))
    );
    if let Block::Tool { call, .. } = &mut running {
        call.output = Some(Default::default());
    }
    assert_eq!(
        now_doing(&[running]),
        None,
        "a finished call leaves the line on Thinking"
    );
    assert_eq!(now_doing(&[Block::Text("Done".into())]), None);
}

#[test]
fn the_now_line_starts_then_generates_with_a_live_summary() {
    assert_eq!(
        now_line(None, false, None, None),
        (Now::Generating, "Thinking…".into(), None)
    );
    // The latest thought is the summary; a running call outranks it.
    assert_eq!(
        now_line(None, false, None, Some("Reading the gateway routes…".into())),
        (Now::Generating, "Reading the gateway routes…".into(), None)
    );
    assert_eq!(
        now_line(
            None,
            false,
            Some(("Running", "cargo test".into())),
            Some("A thought…".into())
        ),
        (Now::Generating, "Running".into(), Some("cargo test".into()))
    );
    // A call with nothing to name shows its verb alone.
    assert_eq!(
        now_line(None, false, Some(("Working", String::new())), None),
        (Now::Generating, "Working".into(), None)
    );
    // Waiting on the person comes before the call it waits on; a step before the model starts comes before both.
    assert_eq!(
        now_line(None, true, Some(("Running", "rm -rf build".into())), None),
        (Now::Waiting, "Waiting for you".into(), None)
    );
    assert_eq!(
        now_line(
            Some(("Running the setup script".into(), Some("npm ci".into()))),
            true,
            None,
            None
        ),
        (Now::Starting, "Running the setup script".into(), Some("npm ci".into()))
    );
}

#[test]
fn a_session_being_made_says_its_step() {
    let new = |worktree: bool, review: Option<u64>, base: Option<&str>| NewSession {
        project_id: String::new(),
        agent: nexus_workbench::event::SessionAgent::Claude,
        model: None,
        permission_mode: "default".into(),
        effort: None,
        via: nexus_workbench::event::Via::Nexus,
        provider: None,
        worktree,
        review,
        base: base.map(String::from),
        text: "Fix the login".into(),
        attachments: Default::default(),
    };
    assert_eq!(
        start_words(&new(true, None, Some("origin/release")), false),
        "Creating a worktree from release…"
    );
    assert_eq!(
        start_words(&new(true, None, None), false),
        "Creating a worktree from main…"
    );
    assert_eq!(
        start_words(&new(true, Some(123), None), false),
        "Checking out pull request #123…"
    );
    assert_eq!(
        start_words(&new(false, None, None), true),
        "Starting the cloud machine…"
    );
    assert_eq!(start_words(&new(false, None, None), false), "Starting the session…");
}

#[test]
fn a_running_setup_script_is_a_step_before_the_model() {
    let mut row = nexus_workbench::setup_timeline::SetupRow::new("setup");
    row.command = "npm ci".into();
    row.status = nexus_workbench::event::SetupStatus::Running;
    assert_eq!(
        setup_running(&[Block::Setup(Box::new(row.clone()))]),
        Some("npm ci".into())
    );
    row.status = nexus_workbench::event::SetupStatus::Done;
    assert_eq!(setup_running(&[Block::Setup(Box::new(row))]), None);
}

#[test]
fn a_send_waiting_on_subsessions_counts_them() {
    use nexus_workbench::send_step::Step;
    assert_eq!(
        send_step_words(&Step::Subsessions { count: 1 }),
        "Waiting for 1 subsession…"
    );
    assert_eq!(
        send_step_words(&Step::Subsessions { count: 3 }),
        "Waiting for 3 subsessions…"
    );
}

#[test]
fn a_turn_keeps_its_icon_and_the_next_message_draws_again() {
    let turn = [
        user(2, "Fix it", false, false),
        Block::Thinking("Reading.".into(), None),
    ];
    let seed = turn_seed("session", &turn);
    // Work within the turn does not change it.
    let mut later = turn.to_vec();
    later.push(tool("Bash", "cargo test"));
    assert_eq!(turn_seed("session", &later), seed);
    // A new message, or another session, does.
    later.push(user(9, "And the docs", false, false));
    assert_ne!(turn_seed("session", &later), seed);
    assert_ne!(turn_seed("other", &turn), seed);
}

#[test]
fn the_summary_is_the_latest_thoughts_first_sentence_of_this_turn() {
    let thought = |text: &str| Block::Thinking(text.into(), None);
    let blocks = [
        thought("An old thought."),
        user(2, "Now fix it", false, false),
        thought("**Reading the routes.** Then the tests."),
        thought("Comparing the two retry paths: the first one waits."),
    ];
    assert_eq!(thought_summary(&blocks), Some("Comparing the two retry paths…".into()));
    // Markdown's marks go, and the first sentence stands alone.
    assert_eq!(thought_summary(&blocks[..3]), Some("Reading the routes…".into()));
    // A new message starts a turn with no thought yet.
    assert_eq!(thought_summary(&blocks[..2]), None);
    // A long sentence is cut at a word, with one ellipsis.
    let long = thought(&"word ".repeat(30));
    let summary = thought_summary(&[long]).unwrap();
    assert!(
        summary.chars().count() <= SUMMARY + 1 && summary.ends_with("word…"),
        "{summary}"
    );
}

#[test]
fn a_message_sent_into_the_turn_leaves_the_now_line_on_the_call() {
    let blocks = [tool("Bash", "cargo test"), user(2, "also check the docs", false, false)];
    assert_eq!(now_doing(&blocks), Some(("Running", "cargo test".into())));
}

fn user(seq: i64, text: &str, linked: bool, rewound: bool) -> Block {
    Block::User {
        seq,
        at: 0,
        text: text.into(),
        from: linked.then(|| nexus_workbench::event::Sender::Session {
            thread_id: "lead".into(),
            title: "Lead".into(),
        }),
        rewound,
        images: 0,
        image_data: Vec::new(),
    }
}
