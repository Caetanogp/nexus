//! Reading linked sessions' results back, and a round trip through the core's own frame.

use std::collections::HashMap;

use super::{ReadResult, ResultAvailability, ResultTurnEnd, is_result_batch, own_results, session_results};
use crate::branch_changes::{BranchChanges, ChangedFile, DiffStat};
use crate::event::SessionAgent;
use crate::linked::results::{RESULTS_HEADER, ResultStatus, SessionResult};
use crate::turn_files::FileStatus;

fn batch() -> String {
    format!(
        "{RESULTS_HEADER}\n<nexus-session-result session=\"child/one\" title=\"Builder &lt;one&gt;\" agent=\"codex\" status=\"completed\" seq=\"7\">Use &lt;script&gt; as text &amp; keep &amp;lt; escaped.</nexus-session-result>\n<nexus-session-result session=\"reviewer\" title=\"Reviewer\" agent=\"claude\" status=\"failed\" seq=\"9\">The review failed.</nexus-session-result>"
    )
}

#[test]
fn reads_the_cores_escaped_batched_frames_as_separate_reports() {
    let text = batch();
    assert!(is_result_batch(&text));
    let results = session_results(&text).expect("a batch");
    assert_eq!(
        results[0],
        ReadResult {
            session_id: "child/one".into(),
            title: "Builder <one>".into(),
            agent: SessionAgent::Codex,
            status: ResultStatus::Completed,
            text: "Use <script> as text & keep &lt; escaped.".into(),
            report: false,
            turn_end: ResultTurnEnd::try_from(7).ok(),
            availability: ResultAvailability::Unknown,
            branch: None,
            base: None,
            stat: None,
            tests: None,
            files: vec![],
            more_files: 0,
        }
    );
    assert_eq!(results[1].session_id, "reviewer");
    assert_eq!(results[1].status, ResultStatus::Failed);
    assert_eq!(results[1].status_label(), "Failed");
}

#[test]
fn refuses_a_partial_or_malformed_batch() {
    let text = batch();
    assert_eq!(session_results(&format!("{text}\n<malformed>")), None);
    assert_eq!(session_results(&text[..text.len() - 5]), None);
    assert_eq!(session_results(RESULTS_HEADER), None);
    assert_eq!(session_results(&format!("{RESULTS_HEADER}\n")), None);
    assert_eq!(session_results("Plain message"), None);
    let zero = text.replace("seq=\"7\"", "seq=\"07\"");
    assert_eq!(session_results(&zero), None);
    let overflow = text.replace("seq=\"7\"", "seq=\"9223372036854775808\"");
    assert_eq!(session_results(&overflow), None);
    let unknown = text.replace("agent=\"codex\"", "agent=\"gemini\"");
    assert_eq!(session_results(&unknown), None);
}

#[test]
fn legacy_cut_markers_are_hints_and_explicit_complete_frames_ignore_them() {
    let saved = crate::linked::results::cut_message(&"a".repeat(12_000));
    let cut = saved.find('\n').expect("cut marker after the prefix");
    let read = |seq: &str, attribute: &str, body: &str| {
        let frame = format!(
            "{RESULTS_HEADER}\n<nexus-session-result session=\"child\" title=\"Child\" agent=\"codex\" status=\"completed\" seq=\"{seq}\"{attribute}>{body}</nexus-session-result>"
        );
        session_results(&frame).expect("valid frame").remove(0)
    };
    let legacy = read("47", "", &saved);
    let (turn, prefix) = legacy.page_request().expect("legacy preview candidate");
    assert_eq!(i64::from(turn), 47);
    assert_eq!(prefix, &saved[..cut]);
    assert!(legacy.is_preview());
    let complete = read("47", " availability=\"complete\"", &saved);
    assert!(!complete.is_preview() && complete.page_request().is_none());
    let report = read("-47", "", &saved);
    assert!(report.report && report.turn_end.is_none() && report.page_request().is_none());
    let forged = read("47", "", &saved[cut..]);
    assert!(forged.page_request().is_none());
}

/// A batch with a Nexus child reads as its cards: the orchestra starts Nexus children, and the core writes
/// their frames.
#[test]
fn reads_a_nexus_childs_frame() {
    let result = SessionResult {
        session_id: "t_nexus".into(),
        title: "Nexus child".into(),
        agent: SessionAgent::Nexus,
        status: ResultStatus::Completed,
        last_message: "Done".into(),
        availability: ResultAvailability::Unknown,
        cost_usd: 0.0,
        branch: None,
        base: None,
        changes: None,
        tests: None,
        seq: 3,
    };
    let text = format!("{RESULTS_HEADER}\n{}", result.frame());
    let read = session_results(&text).expect("a batch");
    assert_eq!(read[0].agent, SessionAgent::Nexus);
    assert_eq!(read[0].text, "Done");
}

#[test]
fn reads_what_the_core_writes() {
    let result = SessionResult {
        session_id: "t_child".into(),
        title: "Fix \"quotes\" & <tags>".into(),
        agent: SessionAgent::Claude,
        status: ResultStatus::Stopped,
        last_message: "Stopped at <b> & \"done\"".into(),
        availability: ResultAvailability::Unknown,
        cost_usd: 0.0,
        branch: None,
        base: None,
        changes: None,
        tests: None,
        seq: 12,
    };
    let text = format!("{RESULTS_HEADER}\n{}", result.frame());
    let read = session_results(&text).expect("a batch");
    assert_eq!(read[0].title, result.title);
    assert_eq!(read[0].text, result.last_message);
    assert_eq!(read[0].status_label(), "Stopped");
}

/// A frame with a branch, its changes and a Tests line reads back whole: the message as it was, and the rest in
/// their own fields. A report's frame reads too.
#[test]
fn reads_a_frames_branch_changes_and_tests_line() {
    let file = |path: &str, added, removed, status| ChangedFile {
        path: path.into(),
        added,
        removed,
        status,
    };
    let result = SessionResult {
        session_id: "t_child".into(),
        title: "Rounding fix".into(),
        agent: SessionAgent::Nexus,
        status: ResultStatus::Completed,
        last_message: "Totals round once.\nTests: cargo test -p checkout, 41 passed".into(),
        availability: ResultAvailability::Unknown,
        cost_usd: 0.0,
        branch: Some("nexus/rounding-fix-c3d4".into()),
        base: Some("origin/main".into()),
        changes: Some(BranchChanges {
            files: vec![
                file("src/totals.rs", 30, 10, FileStatus::Modified),
                file("tests/a \"b\".rs", 8, 2, FileStatus::Added),
            ],
            file_count: 3,
            added: 40,
            removed: 12,
            uncommitted: true,
            seq: 12,
        }),
        tests: Some("Tests: cargo test -p checkout, 41 passed".into()),
        seq: 12,
    };
    let report = SessionResult {
        seq: -4,
        changes: None,
        ..result.clone()
    };
    let text = format!("{RESULTS_HEADER}\n{}\n{}", result.frame(), report.frame());
    let read = session_results(&text).expect("a batch");
    assert_eq!(read[0].text, result.last_message);
    assert_eq!(read[0].branch.as_deref(), Some("nexus/rounding-fix-c3d4"));
    assert_eq!(read[0].base.as_deref(), Some("origin/main"));
    assert_eq!(read[0].tests, result.tests);
    assert_eq!(
        read[0].stat,
        Some(DiffStat {
            files: 3,
            added: 40,
            removed: 12,
            uncommitted: true
        })
    );
    assert_eq!(
        read[0].files,
        result.changes.as_ref().map(|c| c.files.clone()).unwrap_or_default()
    );
    assert_eq!(read[0].more_files, 1);
    assert!(!read[0].report);
    assert!(read[1].report && read[1].stat.is_none() && read[1].files.is_empty());
    assert_eq!(read[1].text, result.last_message);
    // An attribute a newer core adds is skipped; a broken one makes the batch plain text.
    let newer = text.replacen(" branch=", " later=\"x\" branch=", 1);
    assert_eq!(session_results(&newer).map(|read| read.len()), Some(2));
    assert_eq!(
        session_results(&text.replacen(" files=\"3\"", " files=\"three\"", 1)),
        None
    );
}

#[test]
fn a_batch_shows_as_results_only_in_its_parent_from_its_own_children() {
    let parents: HashMap<&str, Option<&str>> = HashMap::from([
        ("lead", None),
        ("child/one", Some("lead")),
        ("reviewer", Some("lead")),
        ("stranger", Some("elsewhere")),
    ]);
    let parent_of = |id: &str| parents.get(id).copied();
    let parsed = || session_results(&batch());
    assert_eq!(
        own_results(parsed(), "child/one", Some("lead"), parent_of).map(|own| own.len()),
        Some(2)
    );
    // In another session, or with nothing on screen, it is a plain message.
    assert_eq!(own_results(parsed(), "child/one", Some("other"), parent_of), None);
    assert_eq!(own_results(parsed(), "child/one", None, parent_of), None);
    // From a known session that is not a child here: a plain message with all its text.
    assert_eq!(own_results(parsed(), "stranger", Some("lead"), parent_of), None);
    // A deleted sender still counts, so a batch stays a batch after its child goes.
    assert_eq!(
        own_results(parsed(), "gone", Some("lead"), parent_of).map(|own| own.len()),
        Some(2)
    );
}

#[test]
fn drops_the_frames_of_a_known_session_that_is_not_a_child() {
    let parents: HashMap<&str, Option<&str>> =
        HashMap::from([("child/one", Some("elsewhere")), ("reviewer", Some("lead"))]);
    let own = own_results(session_results(&batch()), "reviewer", Some("lead"), |id| {
        parents.get(id).copied()
    });
    assert_eq!(
        own.map(|own| own
            .into_iter()
            .map(|(index, result)| (index, result.session_id))
            .collect::<Vec<_>>()),
        Some(vec![(1, "reviewer".to_string())])
    );
}
