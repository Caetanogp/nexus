use nexus_workbench::linked::results::ResultStatus;

use super::SubsessionCardAction::*;
use super::*;
use nexus_desktop_sessions::code::Status;
use nexus_desktop_sessions::code_folds::said_by_card;

#[test]
fn only_waiting_and_messaging_a_subsession_hide_their_rows() {
    assert!(said_by_card("mcp__nexus_app__wait_sessions"));
    assert!(said_by_card("mcp__nexus_app__message_session"));
    assert!(said_by_card("wait_sessions"));
    // The start is the card itself; the others keep their rows.
    for tool in [
        "mcp__nexus_app__start_session",
        "mcp__nexus_app__stop_session",
        "mcp__nexus_app__list_sessions",
        "mcp__nexus__wait_sessions",
        "Bash",
    ] {
        assert!(!said_by_card(tool), "{tool}");
    }
}

#[test]
fn a_card_runs_then_needs_you_then_ends_as_its_result_says() {
    assert_eq!(card_state(Some(Status::Running), false, None), CardState::Running);
    assert_eq!(card_state(Some(Status::Background), false, None), CardState::Running);
    assert_eq!(
        card_state(None, false, None),
        CardState::Running,
        "just started, not read yet"
    );
    assert_eq!(card_state(Some(Status::NeedsYou), false, None), CardState::Needs);
    assert_eq!(
        card_state(Some(Status::Running), true, None),
        CardState::Needs,
        "an open approval wins"
    );
    let ended = |result| card_state(Some(Status::Idle), false, Some(result));
    assert_eq!(ended(ResultStatus::Completed), CardState::Completed);
    assert_eq!(ended(ResultStatus::Failed), CardState::Failed);
    assert_eq!(ended(ResultStatus::Stopped), CardState::Stopped);
    assert_eq!(
        ended(ResultStatus::Stalled),
        CardState::Needs,
        "a stalled child waits on someone"
    );
    assert_eq!(ended(ResultStatus::Waiting), CardState::Running, "more is to come");
    assert_eq!(card_state(Some(Status::Failed), false, None), CardState::Failed);
    assert_eq!(card_state(Some(Status::Idle), false, None), CardState::Completed);
    assert_eq!(
        card_state(None, false, Some(ResultStatus::Completed)),
        CardState::Completed
    );
}

#[test]
fn a_child_messaged_again_runs_again_on_the_same_card() {
    let result = Some(ResultStatus::Completed);
    assert_eq!(card_state(Some(Status::Running), false, result), CardState::Running);
    assert_eq!(card_state(Some(Status::NeedsYou), false, result), CardState::Needs);
}

#[test]
fn the_step_line_says_what_runs_what_it_asks_or_nothing_once_done() {
    let local = Place::Local;
    assert_eq!(
        step_line(CardState::Running, Some("Run cargo test -p checkout"), None, local).as_deref(),
        Some("Running cargo test -p checkout")
    );
    assert_eq!(
        step_line(CardState::Running, Some("Edit src/tax.rs"), None, local).as_deref(),
        Some("Edit src/tax.rs")
    );
    assert_eq!(
        step_line(CardState::Running, None, None, local).as_deref(),
        Some("Starting…")
    );
    assert_eq!(
        step_line(
            CardState::Needs,
            Some("Run x"),
            Some("Asks to run pnpm db:migrate"),
            local
        )
        .as_deref(),
        Some("Asks to run pnpm db:migrate")
    );
    assert_eq!(
        step_line(CardState::Needs, None, None, local).as_deref(),
        Some("Waiting on you, in its session")
    );
    for state in [CardState::Completed, CardState::Failed, CardState::Stopped] {
        assert_eq!(step_line(state, Some("Run x"), None, local), None);
    }
}

#[test]
fn a_local_child_keeps_todays_words_and_state_mark() {
    let local = place(false, false);
    assert_eq!(local, Place::Local);
    assert_eq!(head_note(CardState::Running, local), None);
    assert!(!cloud_mark(CardState::Running, local));
    assert!(!cloud_mark(CardState::Completed, local));
}

#[test]
fn a_cloud_child_says_it_starts_in_the_cloud_until_it_answers() {
    // Just started: nothing here has read its session or a result yet.
    let starting = place(true, false);
    assert_eq!(starting, Place::CloudStarting);
    assert_eq!(card_state(None, false, None), CardState::Running);
    assert_eq!(
        step_line(CardState::Running, None, None, starting).as_deref(),
        Some(CLOUD_STARTING)
    );
    assert_eq!(head_note(CardState::Running, starting), Some("Starting in the cloud"));
    assert!(cloud_mark(CardState::Running, starting));
    // It answered: no starting words, and no guessed step for a log this app does not read.
    let answered = place(true, true);
    assert_eq!(head_note(CardState::Running, answered), None);
    assert_eq!(step_line(CardState::Running, None, None, answered), None);
    assert!(cloud_mark(CardState::Completed, answered));
    // A failed cloud child ends failed, with the failed mark: never left starting.
    assert_eq!(card_state(None, false, Some(ResultStatus::Failed)), CardState::Failed);
    assert_eq!(head_note(CardState::Failed, starting), None);
    assert!(!cloud_mark(CardState::Failed, answered));
}

#[test]
fn the_time_runs_while_it_works_and_stops_when_it_ends() {
    let minute = 60_000;
    assert_eq!(
        time_label(CardState::Running, minute, 2 * minute, 5 * minute).as_deref(),
        Some("4m")
    );
    assert_eq!(
        time_label(CardState::Completed, minute, 10 * minute, 60 * minute).as_deref(),
        Some("9m")
    );
    assert_eq!(time_label(CardState::Running, 0, 0, minute), None, "no start known");
}

#[test]
fn a_finished_branch_says_where_it_goes() {
    assert_eq!(
        branch_line(Some("nexus/tax-a1b2"), Some("origin/main"), false).as_deref(),
        Some("nexus/tax-a1b2")
    );
    assert_eq!(
        branch_line(Some("nexus/rounding-c3d4"), Some("origin/main"), true).as_deref(),
        Some("nexus/rounding-c3d4 → main")
    );
    assert_eq!(branch_line(Some("nexus/x"), None, true).as_deref(), Some("nexus/x"));
    assert_eq!(branch_line(None, Some("main"), true), None);
    assert_eq!(branch_line(Some(""), None, false), None);
}

#[test]
fn changes_show_once_the_branch_changed_something() {
    let changes = Changes {
        added: 212,
        removed: 4,
        files: 3,
    };
    assert_eq!(shown_changes(Some(changes)), Some(changes));
    assert_eq!(changes.files_label(), "· 3 files");
    assert_eq!(Changes { files: 1, ..changes }.files_label(), "· 1 file");
    assert_eq!(shown_changes(Some(Changes::default())), None);
    assert_eq!(shown_changes(None), None);
}

#[test]
fn the_actions_follow_the_state() {
    let local = Reach {
        controlled: true,
        inline_answer: true,
        for_session: false,
        branch: true,
    };
    assert_eq!(actions(CardState::Running, local, false), [Open, Message, Stop]);
    assert_eq!(actions(CardState::Needs, local, false), [Allow, Deny, Open]);
    // The agent offers a rule for the session: the approval card's three answers, in the canon's order.
    let session = Reach {
        for_session: true,
        ..local
    };
    assert_eq!(
        actions(CardState::Needs, session, false),
        [Allow, AllowSession, Deny, Open]
    );
    // A question or a plan is answered in its session.
    let question = Reach {
        inline_answer: false,
        ..local
    };
    assert_eq!(actions(CardState::Needs, question, false), [Open]);
    // A branch that changed nothing has nothing to merge or review; it can still be discarded.
    assert_eq!(actions(CardState::Completed, local, false), [OpenPr, Discard]);
    assert_eq!(
        actions(CardState::Completed, local, true),
        [Merge, ReviewDiff, OpenPr, Discard]
    );
    assert_eq!(
        actions(CardState::Failed, local, true),
        [Merge, ReviewDiff, OpenPr, Discard]
    );
    // A cloud child: no branch here, and no Stop or answers from this app.
    let cloud = Reach::default();
    assert_eq!(actions(CardState::Running, cloud, true), [Open, Message]);
    assert_eq!(actions(CardState::Needs, cloud, true), [Open]);
    assert!(actions(CardState::Completed, cloud, true).is_empty());
    // A branch on a computer this app does not control: Open PR only, as the merge runs where the branch is.
    let elsewhere = Reach {
        controlled: false,
        ..local
    };
    assert_eq!(actions(CardState::Completed, elsewhere, true), [OpenPr]);
}

#[test]
fn the_answers_say_what_the_approval_card_says() {
    assert_eq!(
        (Allow.label(), AllowSession.label(), Deny.label()),
        ("Allow", "Allow for this session", "Deny")
    );
    assert!(Allow.answers() && AllowSession.answers() && Deny.answers());
    assert!(!Open.answers() && !Stop.answers());
}

#[test]
fn each_state_has_the_canons_mark() {
    use nexus_desktop_sessions::code::Mark;
    assert_eq!(CardState::Running.mark(), Mark::Running);
    assert_eq!(CardState::Needs.mark(), Mark::Needs);
    assert_eq!(CardState::Completed.mark(), Mark::Done);
    assert_eq!(CardState::Failed.mark(), Mark::Failed);
    assert_eq!(CardState::Stopped.mark(), Mark::Stopped);
    assert_eq!(CardState::Running.word(), None);
    assert_eq!(CardState::Needs.word(), Some("Needs you"));
}
