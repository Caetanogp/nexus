//! The plans are probed from the events that change what they are read for, not while drawing.

use super::super::{View, Workspace};
use gpui_kit::{Context, Entity, Task, TestAppContext, VisualTestContext, Window};
use serde_json::json;
use std::sync::Arc;

const ID: &str = "plan-probe-thread";

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            super::super::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        // No store read: the test lists the session itself.
        workspace._code_poll = Task::ready(());
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// Lists the session as `machine`'s.
fn list(workspace: &mut Workspace, machine: &str) {
    let thread = serde_json::from_value(json!({
        "id": ID, "projectId": "server-project", "title": "Fixture", "agent": "codex",
        "model": "wide", "permissionMode": "default", "effort": null, "via": "subscription",
        "status": "idle", "costUsd": 0.0, "nexusSessions": [], "contextTokens": null,
        "contextWindow": null, "createdAt": 0, "updatedAt": 1, "archived": false, "parentThreadId": null,
    }))
    .unwrap();
    let mut session = crate::code::CodeSession::of(thread);
    session.machine = Some(machine.into());
    workspace.code_list.archived = vec![session];
}

fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    list(workspace, "server-a");
    let view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
    workspace.set_view(View::Code(view), cx);
}

/// Opening a server's session reads that server's plans at once, before any frame draws: this computer's reading goes.
#[gpui_kit::test]
fn opening_a_servers_session_follows_its_host_without_a_frame(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.plan_probe.set_reading(Some(Ok(Vec::new())));
        workspace.plan_probe.answer_in_test("server-a");
        open(workspace, window, cx);
        assert_eq!(workspace.plan_probe.host(), Some("server-a"), "set_view probed");
        assert!(
            workspace.plan_probe.reading().is_none(),
            "this computer's reading is not the server's"
        );
    });
}

/// The session moving to another machine with no event that probes is met by the working tick.
#[gpui_kit::test]
fn the_working_tick_meets_a_change_no_event_probed(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.plan_probe.answer_in_test("server-a");
        workspace.plan_probe.answer_in_test("server-b");
        open(workspace, window, cx);
    });
    workspace.update(cx, |workspace, _| list(workspace, "server-b"));
    cx.executor().advance_clock(crate::wakeups::UNFOCUSED);
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        assert_eq!(workspace.plan_probe.host(), Some("server-b"), "the tick probed");
    });
}

#[gpui_kit::test]
fn opening_cloud_uses_the_device_probe_without_assuming_the_local_account(cx: &mut TestAppContext) {
    use super::super::usage_meter::PlanRead;
    use nexus_desktop_core::settings::{MachineSetting, Settings};
    use nexus_workbench::event::{RuntimeAccount, SessionAgent, SessionConnection};
    use nexus_workbench::plans::PlanUsage;

    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let mut settings = Settings::default();
        settings.machines.push(MachineSetting {
            id: "server-a".into(),
            name: "Cloud".into(),
            kind: "cloud".into(),
            ssh: String::new(),
            cloud: None,
        });
        workspace.machine_source.sync(&settings);
        let mut plan = PlanUsage::signed_out(SessionAgent::Claude, None);
        plan.signed_in = true;
        plan.limits.push(nexus_workbench::plans::Limit {
            label: "Session".into(),
            used_percent: 28.,
            resets_at: Some(crate::code::now_ms() + 3_600_000),
            models: Vec::new(),
        });
        plan.email = Some("local@example.org".into());
        workspace.plan_probe.set_reading(Some(Ok(vec![plan.clone()])));
        list(workspace, "server-a");
        workspace.code_list.archived[0].agent = SessionAgent::Claude;
        let view = super::super::code_view::new_code_view(ID.into(), window, cx);
        workspace.set_view(View::Code(view), cx);
        assert_eq!(workspace.plan_probe.host(), None, "this host does not answer wb_plans");
        let palette = crate::palette::Palette::expected_at_launch();
        assert!(matches!(
            workspace.composer_plan(),
            Some((_, PlanRead::NotReported(SessionAgent::Claude), _))
        ));
        // This computer saved the Claude sign-in it puts on cloud machines: the machine runs on it.
        workspace.plan_probe.set_cloud_claude(true);
        assert!(matches!(
            workspace.composer_plan(),
            Some((_, PlanRead::Read(Some(_)), _))
        ));
        workspace.plan_probe.forget();
        assert!(!workspace.plan_probe.cloud_claude(), "another sign-in reads it again");
        workspace.plan_probe.set_reading(Some(Ok(vec![plan])));
        workspace.plan_probe.set_cloud_claude(true);
        // A reported account still decides, whatever sign-in this computer gave.
        for (email, expected) in [("other@example.org", false), ("LOCAL@example.org", true)] {
            workspace.code_list.archived[0].connection = Some(Box::new(SessionConnection {
                account: Some(RuntimeAccount {
                    kind: "subscription".into(),
                    email: Some(email.into()),
                    plan: None,
                }),
                ..Default::default()
            }));
            assert_eq!(
                matches!(workspace.composer_plan(), Some((_, PlanRead::Read(Some(_)), _))),
                expected,
                "{email}"
            );
            let gauge = workspace.usage_parts(palette).expect("Claude plan gauge");
            assert!(!gauge.hint.contains("wb_plans"), "{}", gauge.hint);
            if expected {
                assert_eq!(gauge.text.as_deref(), Some("28%"));
                assert!(gauge.hint.starts_with("5-hour limit: 28% used."), "{}", gauge.hint);
            } else {
                assert!(gauge.text.is_none());
                assert!(gauge.hint.contains("can't read"), "{}", gauge.hint);
            }
        }
    });
}

/// A Claude plan reading of `email` with 28% of its session limit used.
fn claude_plan(email: &str) -> nexus_workbench::plans::PlanUsage {
    use nexus_workbench::event::SessionAgent;
    let mut plan = nexus_workbench::plans::PlanUsage::signed_out(SessionAgent::Claude, None);
    plan.signed_in = true;
    plan.email = Some(email.into());
    plan.limits.push(nexus_workbench::plans::Limit {
        label: "Session".into(),
        used_percent: 28.,
        resets_at: Some(crate::code::now_ms() + 3_600_000),
        models: Vec::new(),
    });
    plan
}

fn cloud_settings(id: &str) -> nexus_desktop_core::settings::Settings {
    let mut settings = nexus_desktop_core::settings::Settings::default();
    settings.machines.push(nexus_desktop_core::settings::MachineSetting {
        id: id.into(),
        name: "Cloud".into(),
        kind: "cloud".into(),
        ssh: String::new(),
        cloud: None,
    });
    settings
}

/// A cloud machine whose host answers `wb_plans` reads the sign-in it runs on. Its reading shows, even when this
/// computer has no Claude sign-in for cloud machines and its own plan is another account.
#[gpui_kit::test]
fn a_cloud_host_that_answers_shows_its_own_plan(cx: &mut TestAppContext) {
    use super::super::usage_meter::PlanRead;
    use nexus_workbench::event::SessionAgent;

    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.machine_source.sync(&cloud_settings("cloud-a"));
        workspace.plan_probe.answer_in_test("cloud-a");
        list(workspace, "cloud-a");
        workspace.code_list.archived[0].agent = SessionAgent::Claude;
        let view = super::super::code_view::new_code_view(ID.into(), window, cx);
        workspace.set_view(View::Code(view), cx);
        assert_eq!(workspace.plan_probe.host(), Some("cloud-a"));
        workspace.plan_probe.set_cloud_claude(false);
        workspace
            .plan_probe
            .finish(Ok(vec![claude_plan("machine@example.org")]));
        assert!(matches!(
            workspace.composer_plan(),
            Some((_, PlanRead::Read(Some(_)), _))
        ));
        let gauge = workspace
            .usage_parts(crate::palette::Palette::expected_at_launch())
            .expect("Claude plan gauge");
        assert_eq!(gauge.text.as_deref(), Some("28%"));
    });
}

/// A session on a machine the app does not list yet (Gateway's sync is ahead of it) is read here, never sent
/// `wb_plans`, and shows this computer's reading only when it is the session's.
#[gpui_kit::test]
fn a_machine_not_listed_yet_reads_here_and_shows_only_our_plan(cx: &mut TestAppContext) {
    use super::super::usage_meter::PlanRead;
    use nexus_workbench::event::SessionAgent;

    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .plan_probe
            .set_reading(Some(Ok(vec![claude_plan("local@example.org")])));
        list(workspace, "cloud-unlisted");
        workspace.code_list.archived[0].agent = SessionAgent::Claude;
        let view = super::super::code_view::new_code_view(ID.into(), window, cx);
        workspace.set_view(View::Code(view), cx);
        assert_eq!(workspace.plan_probe.host(), None);
        assert!(matches!(
            workspace.composer_plan(),
            Some((_, PlanRead::NotReported(SessionAgent::Claude), _))
        ));
        workspace.plan_probe.set_cloud_claude(true);
        assert!(matches!(
            workspace.composer_plan(),
            Some((_, PlanRead::Read(Some(_)), _))
        ));
    });
}
