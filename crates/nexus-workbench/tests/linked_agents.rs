//! Subsessions of another agent through the public workbench, with the stand-ins: an agent Gateway has no route for
//! runs on the person's own sign-in. The per-agent switch gates starts and handoffs. A signed-out agent's failure
//! reaches the parent as its result. The cross-agent switch applies on both routes, and unsupported modes are refused.

use crate::support;

use std::time::Duration;

use nexus_workbench::event::{SessionAgent, TurnStatus, Via};
use nexus_workbench::{
    HandOff, Limits, NewThread, OrchCode, ResultStatus, SubsessionAgents, Subsessions, Wait, WaitMode,
};
use support::*;

/// The parent's wait for `child`, answered once it ended.
async fn result_of(s: &Setup, parent: &str, child: &str) -> nexus_workbench::SessionResult {
    let answer = s
        .workbench
        .wait_children(
            parent,
            Wait {
                session_ids: Some(vec![child.to_string()]),
                timeout: Duration::from_secs(60),
                mode: WaitMode::All,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    answer
        .results
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no result for {child}"))
}

#[tokio::test]
async fn turning_antigravity_off_refuses_start_and_handoff() {
    let s = setup("agents-antigravity-off", Limits::default());
    s.workbench.set_subsessions(Subsessions {
        agents: SubsessionAgents::default().with(SessionAgent::Antigravity, false),
        ..Subsessions::default()
    });
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let refused = s
        .workbench
        .start_child(&lead.id, child(SessionAgent::Antigravity, "Review the changelog"))
        .await
        .err()
        .unwrap_or_else(|| panic!("started Antigravity while it is off"));
    assert_eq!(refused.code, OrchCode::AgentNotAllowed);
    assert!(
        refused.message.contains("turned Antigravity off for subsessions")
            && refused.message.contains("Settings › This computer › Subsessions"),
        "{}",
        refused.message
    );
    let refused = s.workbench.hand_off(&lead.id, antigravity_handoff()).await.err();
    assert_eq!(refused.map(|e| e.code), Some(OrchCode::AgentNotAllowed));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn an_antigravity_subsession_of_a_gateway_lead_runs_on_the_persons_own_sign_in_by_default() {
    let s = setup("agents-antigravity", Limits::default());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    assert_eq!(lead.via, Via::Nexus);
    let done = finished_child(&s, &lead.id, child(SessionAgent::Antigravity, "Review the changelog")).await;
    assert_eq!(
        (done.agent, done.via, done.account),
        (SessionAgent::Antigravity, Via::Subscription, None)
    );
    let launch = launches_of(&s, &done.id).pop().unwrap_or_else(|| panic!("a launch"));
    assert_eq!(
        (launch.agent, launch.via),
        (SessionAgent::Antigravity, Via::Subscription)
    );
    let result = result_of(&s, &lead.id, &done.id).await;
    assert_eq!(result.status, ResultStatus::Completed);
    assert!(
        result.last_message.contains("Review the changelog"),
        "{}",
        result.last_message
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn a_nexus_subsession_of_a_subscription_lead_runs_through_gateway() {
    let s = setup("agents-nexus-gateway", Limits::default());
    let lead = root_at_work(
        &s,
        NewThread {
            via: Via::Subscription,
            ..new_root(&s.project, "relay Plan the release")
        },
    )
    .await;
    let done = finished_child(&s, &lead.id, child(SessionAgent::Nexus, "Review the changelog")).await;
    assert_eq!((done.agent, done.via), (SessionAgent::Nexus, Via::Nexus));
    let launch = launches_of(&s, &done.id).pop().unwrap_or_else(|| panic!("a launch"));
    assert_eq!((launch.agent, launch.via), (SessionAgent::Nexus, Via::Nexus));
    assert_eq!(result_of(&s, &lead.id, &done.id).await.status, ResultStatus::Completed);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn antigravity_accepts_a_handoff_by_default() {
    let s = setup("agents-antigravity-handoff", Limits::default());
    let lead = root(
        &s,
        NewThread {
            via: Via::Subscription,
            ..new_root(&s.project, "Plan the release")
        },
    )
    .await;
    let next = s
        .workbench
        .hand_off(&lead.id, antigravity_handoff())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((next.agent, next.via), (SessionAgent::Antigravity, Via::Subscription));
    let events = wait_for(&s.workbench, &next.id, |events| turn_ends(events).len() == 1).await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

fn antigravity_handoff() -> HandOff {
    HandOff {
        agent: SessionAgent::Antigravity,
        prompt: "Go on with the release".into(),
        title: None,
        model: None,
        effort: None,
    }
}

/// Nexus does not read a harness's sign-in before a subsession starts: the start goes ahead, and a signed-out agent's
/// own failure is the subsession's result, naming the agent and where to sign in.
#[tokio::test]
async fn a_signed_out_agents_failure_reaches_the_parent_as_its_result() {
    let s = setup("agents-signed-out", Limits::default());
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_AGY_SIGNED_OUT".into(), "1".into());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let done = finished_child(&s, &lead.id, child(SessionAgent::Antigravity, "Review the changelog")).await;
    let result = result_of(&s, &lead.id, &done.id).await;
    assert_eq!(result.status, ResultStatus::Failed);
    assert!(
        result.last_message.contains("Antigravity is not signed in")
            && result
                .last_message
                .contains("Run `agy` in a terminal and sign in with Google"),
        "{}",
        result.last_message
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_bind_failure_reaches_the_parent_with_the_notice() {
    let s = setup("grok-bind-failure", Limits::default());
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_GROK_BIND_FAILURE".into(), "1".into());
    let lead = root_at_work(&s, new_root(&s.project, "relay Plan the release")).await;
    let worker = finished_child(
        &s,
        &lead.id,
        nexus_workbench::StartChild {
            permission_mode: Some(nexus_workbench::event::PermissionMode::Default),
            ..child(SessionAgent::Grok, "Read the changelog")
        },
    )
    .await;
    let result = result_of(&s, &lead.id, &worker.id).await;
    assert_eq!(result.status, ResultStatus::Failed);

    let events = s.workbench.events(&worker.id, 0).expect("read the worker's events");
    let notice = events
        .iter()
        .find_map(|row| match &row.event {
            nexus_workbench::event::WbEvent::Notice { text, .. }
                if text.starts_with("Grok could not set up its session") =>
            {
                Some(text)
            }
            _ => None,
        })
        .expect("the Grok setup failure notice");
    assert_eq!(&result.last_message, notice);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With "Enable cross-agent subsessions" off, a lead starts only its own agent's subsessions, on Gateway and on the
/// person's plan; the refusal names the setting. Off again, another agent starts.
#[tokio::test]
async fn disabling_cross_agent_subsessions_refuses_another_agent_on_every_route() {
    let s = setup("agents-cross-off", Limits::default());
    s.workbench.set_subsessions(Subsessions {
        cross_agent_off: true,
        ..Subsessions::default()
    });
    for via in [Via::Nexus, Via::Subscription] {
        let lead = root(
            &s,
            NewThread {
                via,
                ..new_root(&s.project, "Plan the release")
            },
        )
        .await;
        for other in [SessionAgent::Codex, SessionAgent::Antigravity, SessionAgent::Nexus] {
            let refused = s
                .workbench
                .start_child(&lead.id, child(other, "Review it"))
                .await
                .err()
                .unwrap_or_else(|| panic!("{via:?}: started {other:?}"));
            assert_eq!(refused.code, OrchCode::AgentNotAllowed, "{via:?} {other:?}");
            assert!(
                refused
                    .message
                    .contains("turned off \"Enable cross-agent subsessions\"")
                    && refused.message.contains("only Claude Code subsessions")
                    && refused.message.contains("Settings › This computer › Subsessions"),
                "{}",
                refused.message
            );
        }
        let own = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Build it")).await;
        assert_eq!((own.agent, own.via), (SessionAgent::Claude, via));
    }
    s.workbench.set_subsessions(Subsessions::default());
    let lead = root(&s, new_root(&s.project, "Plan again")).await;
    let codex = finished_child(&s, &lead.id, child(SessionAgent::Codex, "Review it")).await;
    assert_eq!(codex.agent, SessionAgent::Codex);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn an_opencode_subsession_refused_in_auto_lists_modes_under_its_lead() {
    use nexus_workbench::event::PermissionMode;
    let s = setup("agents-opencode-no-auto", Limits::default());
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::Auto,
            ..new_root(&s.project, "Plan the release")
        },
    )
    .await;
    let refused = s
        .workbench
        .start_child(
            &lead.id,
            nexus_workbench::StartChild {
                permission_mode: Some(PermissionMode::Auto),
                ..child(SessionAgent::Opencode, "Review it")
            },
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("an OpenCode subsession ran in Auto"));
    assert_eq!(refused.code, OrchCode::BadInput);
    assert_eq!(
        refused.message,
        "OpenCode has no Auto mode: it has no reviewer that decides which actions run. \
         The modes it offers here: permission_mode plan or default or acceptEdits."
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A lead lowered to Plan only takes its OpenCode subsession to Plan only, OpenCode's `plan` agent: it never runs above
/// its lead.
#[cfg(feature = "opencode")]
#[tokio::test]
async fn lowering_a_lead_takes_an_opencode_subsession_to_plan_only() {
    use nexus_workbench::event::PermissionMode;
    let s = setup("agents-lower-opencode", Limits::default());
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::Default,
            ..new_root(&s.project, "Plan the release")
        },
    )
    .await;
    let done = finished_child(&s, &lead.id, child(SessionAgent::Opencode, "Review it")).await;
    assert_eq!(done.permission_mode, PermissionMode::Default);
    let refused = s
        .workbench
        .update(&done.id, mode(PermissionMode::Auto))
        .expect_err("OpenCode has no Auto mode");
    assert_eq!(
        refused.to_string(),
        "OpenCode has no Auto mode: it has no reviewer that decides which actions run. \
         The modes it offers here: permission_mode plan or default."
    );
    s.workbench
        .update(&lead.id, mode(PermissionMode::Plan))
        .unwrap_or_else(|e| panic!("{e}"));
    until("the OpenCode subsession is in Plan only", || {
        thread(&s.workbench, &done.id).permission_mode == PermissionMode::Plan
    })
    .await;
    assert!(thread(&s.workbench, &done.id).halt.is_none());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn lowering_a_lead_stops_an_opencode_subsession_that_needs_a_restart() {
    use nexus_workbench::event::PermissionMode;
    let s = setup("agents-restart-opencode", Limits::default());
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "Plan the release")
        },
    )
    .await;
    let done = finished_child(
        &s,
        &lead.id,
        nexus_workbench::StartChild {
            permission_mode: Some(PermissionMode::BypassPermissions),
            ..child(SessionAgent::Opencode, "Review it")
        },
    )
    .await;
    assert_eq!(done.permission_mode, PermissionMode::BypassPermissions);
    assert_eq!(done.started_mode, Some(PermissionMode::BypassPermissions));
    assert!(s.workbench.is_live(&done.id));

    s.workbench
        .update(&lead.id, mode(PermissionMode::Default))
        .expect("lower the lead's permissions");
    until_stopped(&s.workbench, &done.id).await;
    let lowered = thread(&s.workbench, &done.id);
    assert_eq!(lowered.permission_mode, PermissionMode::Default);
    assert_eq!(lowered.started_mode, None);

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
