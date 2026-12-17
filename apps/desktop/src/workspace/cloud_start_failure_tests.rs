//! Cloud start recovery in a real workspace window with isolated machines.
use crate::attachments::Attachment;
use crate::cloud::{
    CloudStart, project_start,
    waiting::{Message, Waiting},
};
use crate::code_run::CodeEvent;
use crate::workspace::cloud_starts::Starting;
use crate::workspace::{Auth, View, Workspace, code_start_tests::starting};
use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};

const RAW: &str = "Sign in to Nexus to start synthetic PRIVATE_DETAIL";

fn file(id: u64) -> Attachment {
    Attachment {
        id,
        name: format!("{id}.txt"),
        bytes: std::sync::Arc::new(vec![1]),
        media_type: None,
        thumbnail: None,
        artifact: None,
    }
}

pub(in crate::workspace) fn pending(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext, String) {
    let (workspace, cx, draft) = starting(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.auth = Auth::SignedIn;
        workspace.cloud_ui.on = true;
        cx.set_reduce_motion(true);
        let View::Code(view) = &mut workspace.view else {
            unreachable!()
        };
        let pending = view.pending.as_mut().unwrap();
        pending.new.attachments.files.push(file(1));
        pending.new.attachments.upload = Some(Default::default());
        let start = CloudStart {
            request_id: "req-1".into(),
            repo: "acme/web".into(),
            new: pending.new.clone(),
            waiting: Waiting::default(),
            run: project_start::ProjectRun::repo("acme/web"),
            memory: None,
            account: None,
        };
        let mut message = Message {
            text: "Check the tests".into(),
            ..Default::default()
        };
        message.attachments.files.push(file(2));
        start.waiting.push(message);
        pending.cloud = Some(start.clone());
        workspace.code_form.starting = None;
        workspace.cloud_ui.starts.add(Starting {
            draft: draft.clone(),
            start,
            home: None,
            since: std::time::Instant::now(),
            failed: None,
        });
    });
    (workspace, cx, draft)
}

fn fail(workspace: &Entity<Workspace>, draft: String, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(
            vec![CodeEvent::StartFailed {
                draft,
                error: RAW.into(),
            }],
            window,
            cx,
        );
    });
}

#[gpui_kit::test]
fn a_failed_start_wraps_its_full_safe_reason_and_keeps_its_actions_visible(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("pending-sends-when-ready").is_some());
    fail(&workspace, draft, cx);
    let heights = [560., 1400.].map(|width| {
        cx.simulate_resize(size(px(width), px(760.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let notice = cx.debug_bounds("cloud-start-failure-notice").unwrap();
        let text = cx.debug_bounds("cloud-start-failure-text").unwrap();
        let actions = cx.debug_bounds("cloud-start-failure-actions").unwrap();
        assert!(cx.debug_bounds("pending-sends-when-ready").is_none());
        assert!(cx.debug_bounds("start-end").is_none());
        for bounds in [
            text,
            actions,
            cx.debug_bounds("cloud-start-failure-icon").unwrap(),
            cx.debug_bounds("start-retry").unwrap(),
            cx.debug_bounds("start-edit").unwrap(),
        ] {
            assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
            assert!(bounds.left() >= notice.left() && bounds.right() <= notice.right() + px(1.));
            assert!(bounds.top() >= notice.top() && bounds.bottom() <= notice.bottom() + px(1.));
        }
        assert!(text.right() <= actions.left() || text.bottom() <= actions.top());
        text.size.height
    });
    assert!(heights[0] > heights[1] && heights[1] > px(0.), "{heights:?}");
}

#[gpui_kit::test]
fn a_start_failed_event_keeps_the_retry_content_and_hides_raw_text(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    fail(&workspace, draft, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        // With no runtime, a retry must not clear the failure and leave the session busy.
        workspace.retry_pending(window, cx);
        let View::Code(view) = &workspace.view else {
            unreachable!()
        };
        let pending = view.pending.as_ref().unwrap();
        let failed = pending.failed.as_deref().unwrap();
        assert!(!failed.contains("PRIVATE_DETAIL"));
        assert!(!crate::setup::state::waiting(
            &super::super::nexus_sign_in::START_KEY.into(),
            cx
        ));
        let held = pending.cloud.as_ref().unwrap();
        assert_eq!(held.request_id, "req-1");
        assert_eq!(held.waiting.texts().len(), 1);
        assert_eq!(held.new.attachments.files.len(), 1);
        assert_eq!(
            crate::cloud::words::start_failure(held, project_start::NOT_STARTED),
            project_start::NOT_STARTED
        );
        assert!(
            !crate::cloud::words::start_failure(held, &format!("The session ended before it started: {RAW}"))
                .contains(RAW)
        );
        workspace.edit_pending(window, cx);
        assert!(matches!(workspace.view, View::NewCode));
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "Fix the login\n\nCheck the tests"
        );
        assert_eq!(workspace.draft.files.len(), 2);
        assert!(workspace.draft.upload.is_none());
    });
}

#[test]
fn only_a_finished_start_can_edit_after_its_machine_disappears() {
    use crate::cloud::CloudState::{Failed, Gone};
    assert!(
        super::use_machine_actions(Gone, false),
        "a live session or a start still waiting for its reply"
    );
    assert!(
        !super::use_machine_actions(Gone, true),
        "Edit recovers the failed draft"
    );
    assert!(
        super::use_machine_actions(Failed, true),
        "End still checks for unpushed work"
    );
}

#[test]
fn only_the_github_setup_refusals_offer_the_link() {
    for code in [
        "github_connection_required",
        "connection_required",
        "connection_expired",
    ] {
        assert!(super::github_setup_refusal(
            crate::cloud::words::refusal(0, code).unwrap()
        ));
    }
    assert!(!super::github_setup_refusal("Connect GitHub"));
    assert!(!super::github_setup_refusal(
        crate::cloud::words::refusal(0, "repo_setup_unavailable").unwrap()
    ));
}

#[gpui_kit::test]
fn a_hidden_github_refusal_restores_the_setup_action(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.set_view(View::Inbox, cx);
        let start = workspace.cloud_ui.starts.take(&draft).map(|one| one.start);
        let line = crate::cloud::words::refusal(0, "connection_expired").unwrap();
        workspace.project_start_refused(&draft, start, line.into(), window, cx);
        workspace.open_new_code(window, cx);
        workspace.sync_draft(window, cx);
        assert!(!workspace.cloud_ui.on, "the refusal returns the draft to this computer");
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "Fix the login\n\nCheck the tests"
        );
        assert_eq!(workspace.draft.files.len(), 2);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("composer-connect-github").is_some());
}

#[gpui_kit::test]
fn a_hidden_start_keeps_its_reply_and_queued_messages(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, draft) = pending(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code(window, cx);
        assert!(workspace.cloud_ui.starts.going(&draft));
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("Typed later", window, cx));
        workspace.draft.files.push(file(3));
    });
    fail(&workspace, draft.clone(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "Typed later",
            "its messages do not join what is typed for another session"
        );
        let notice = workspace.notices.read(cx).current().map(|notice| notice.text.clone());
        let notice = notice.expect("a notice says so");
        assert!(notice.contains("Fix the login"), "{notice}");
        assert!(!notice.contains("PRIVATE_DETAIL"), "{notice}");
        // Its row opens it, with its failure and its messages. Edit takes them all to New session.
        workspace.open_cloud_session(&draft, window, cx);
        let View::Code(view) = &workspace.view else {
            panic!("the failed session is open");
        };
        assert!(view.pending.as_ref().unwrap().failed.is_some());
        workspace.edit_pending(window, cx);
        assert_eq!(workspace.cloud_ui.starts.iter().count(), 0);
        assert_eq!(
            workspace.composer.text.read(cx).value().as_ref(),
            "Typed later\n\nFix the login\n\nCheck the tests"
        );
        assert_eq!(workspace.draft.files.len(), 3);
    });
}

#[gpui_kit::test]
fn a_start_names_its_step_folds_the_finished_ones_and_keeps_to_the_column(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = pending(cx);
    let start = workspace.read_with(cx, |workspace, _| workspace.starting_cloud().unwrap().clone());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("cloud-start-done").is_none(),
        "a host that reports no steps"
    );
    assert_eq!(
        super::sends_when_ready(Some(&start)),
        "Sends when the machine is ready",
        "no typical time before three starts"
    );

    start.run.at_step(
        &[230, 250, 900],
        &serde_json::json!({ "start": { "version": 1, "now": 90_000, "steps": [
            { "id": "code", "label": "getting_code", "startedAt": 0, "finishedAt": 86_000 },
            { "id": "setup", "label": "running_setup", "startedAt": 86_000, "finishedAt": null }
        ] } }),
    );
    assert_eq!(
        super::sends_when_ready(Some(&start)),
        "Sends when the machine is ready · usually about 4 min"
    );
    for width in [560., 1400.] {
        cx.simulate_resize(size(px(width), px(760.)));
        workspace.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let step = cx.debug_bounds("cloud-start-step").unwrap();
        let done = cx.debug_bounds("cloud-start-done").unwrap();
        let next = cx.debug_bounds("cloud-start-next").unwrap();
        assert!(done.top() >= step.bottom(), "under the running step");
        assert!(
            next.top() > done.top(),
            "the waiting step comes after the finished ones"
        );
        assert!(done.right() <= px(width) && step.right() <= done.right());
    }
}
