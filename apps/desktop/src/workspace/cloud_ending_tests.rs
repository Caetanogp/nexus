//! A cloud session deleted from the sidebar, in the real workspace: its row leaves on the click and stays folded while
//! its machine wakes and is read, and a machine that stays brings the row back.
use core::prelude::v1::test;

use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::{End, Ending};
use crate::cloud::{CloudState, Ended};
use crate::code::cloud_children::tests;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::row_exit::Frame;
use crate::workspace::{Auth, View, Workspace};

const TITLE: &str = "Fix login redirect";

/// One sleeping cloud machine, not read, with Gateway's session `cs_1`.
fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        let mut machine = tests::machine("cm_1", "cs_1", CloudState::Sleeping);
        machine.read = false;
        machine.info.title = Some(TITLE.into());
        workspace.set_cloud_machines(vec![machine]);
        let view = crate::workspace::code_view::new_code_view("cs_1".into(), window, cx);
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn delete(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        Ending::start(workspace, "cm_1", End::Delete, window, cx)
    });
}

fn answer(workspace: &Entity<Workspace>, ended: Result<Ended, String>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.cloud_ended("cs_1", "cm_1".into(), TITLE, End::Delete, ended, window, cx)
    });
}

/// Row `id`'s frame `after` now.
fn row(workspace: &Entity<Workspace>, id: &str, after: Duration, cx: &mut VisualTestContext) -> Option<Frame> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .sidebar
            .state(cx)
            .row_exits
            .frame(id, Instant::now() + after, false)
    })
}

fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.notices.read(cx).current().map(|notice| notice.text.clone())
    })
}

const FOLDED: Duration = Duration::from_secs(1);

#[gpui_kit::test]
fn a_deleted_cloud_row_leaves_on_the_click_and_stays_folded_until_its_machine_is_gone(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    assert!(row(&workspace, "cs_1", FOLDED, cx).is_none());
    delete(&workspace, cx);
    let now = row(&workspace, "cs_1", Duration::ZERO, cx).expect("it leaves");
    assert!(now.leaving && now.moving && now.tint > 0., "it fades and tints at once");
    workspace.read_with(cx, |workspace, _| {
        assert!(
            matches!(workspace.view, View::NewCode),
            "the open session gives way at once"
        );
    });

    // The list is read again while the machine wakes: a row in no list yet stays folded.
    workspace.update(cx, |workspace, cx| workspace.refresh_code(cx));
    cx.run_until_parked();
    assert!(row(&workspace, "cs_1", FOLDED, cx).is_some_and(|row| row.leaving && row.height == 0.));

    // The machine was read: its row goes by the session's id there, and stays folded on the same clock.
    workspace.update(cx, |workspace, cx| {
        workspace.edit_cloud_machines(|machines| machines[0].info.thread_id = Some("t_1".into()));
        Ending::follow(workspace, cx);
    });
    assert!(row(&workspace, "t_1", FOLDED, cx).is_some_and(|row| row.leaving && row.height == 0.));

    answer(&workspace, Ok(Ended::Gone), cx);
    assert_eq!(notice(&workspace, cx), None, "it just left");
    workspace.read_with(cx, |workspace, _| assert!(!workspace.cloud_ui.ending.holds("cm_1")));
}

#[gpui_kit::test]
fn a_delete_that_fails_brings_the_row_back_and_says_why(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    delete(&workspace, cx);
    answer(&workspace, Err("offline".into()), cx);
    let back = row(&workspace, "cs_1", Duration::ZERO, cx).expect("it comes back");
    assert!(!back.leaving && back.ring > 0.);
    assert!(row(&workspace, "cs_1", FOLDED, cx).is_none(), "then it rests");
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("Couldn\u{2019}t delete \u{201c}Fix login redirect\u{201d}: offline")
    );
}

#[gpui_kit::test]
fn commits_on_no_remote_bring_the_row_back_and_ask(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    delete(&workspace, cx);
    answer(&workspace, Ok(Ended::Unpushed(vec!["nexus".into()])), cx);
    assert!(row(&workspace, "cs_1", Duration::ZERO, cx).is_some_and(|row| !row.leaving));
    assert_eq!(notice(&workspace, cx), None, "the question answers instead");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.cloud_ui.questions.first().is_some());
        assert!(!workspace.cloud_ui.ending.holds("cm_1"), "Delete anyway can go");
    });
}

#[gpui_kit::test]
fn a_deleted_session_leaves_no_local_record_and_no_late_read_brings_it_back(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    let listed = || {
        let session = tests::session("t_1", "p", None);
        vec![tests::project("p", Some("cm_1"), vec![session])]
    };
    workspace.update(cx, |workspace, cx| {
        workspace.edit_cloud_machines(|machines| machines[0].info.thread_id = Some("t_1".into()));
        workspace.projects = listed();
        workspace.sending_to_cloud("cs_1", cx);
        workspace.cloud_ui.outgoing.sent(
            "t_1",
            "m_1".into(),
            "And the tests".into(),
            None,
            crate::workspace::cloud_outgoing::Place::Transcript,
        );
    });
    delete(&workspace, cx);
    // The machine can leave the list before the delete answers.
    workspace.update(cx, |workspace, _| workspace.set_cloud_machines(Vec::new()));
    answer(&workspace, Ok(Ended::Gone), cx);
    workspace.update(cx, |workspace, _| {
        assert!(
            workspace.projects.is_empty(),
            "the count and the recents follow at once"
        );
        assert_eq!(workspace.cloud_ui.sessions.sent_to().count(), 0);
        assert_eq!(workspace.cloud_ui.outgoing.waiting("t_1").count(), 0);

        // A read that began before the delete lands now.
        let mut late = listed();
        workspace.code_state.gateway_tree.nest(&mut late);
        assert!(late.is_empty(), "it does not come back");
    });
}
