use futures::StreamExt;
use futures::channel::oneshot;

use super::*;

#[test]
fn prepares_own_login_then_extra_accounts_in_creation_order() {
    let root = tempfile::tempdir().expect("temporary accounts root");
    let agent = SessionAgent::Claude;
    let oldest = root.path().join(agent.as_str()).join("a_2");
    let newest = root.path().join(agent.as_str()).join("a_10");
    std::fs::create_dir_all(&newest).expect("create the newer account");
    std::fs::create_dir_all(&oldest).expect("create the older account");

    let program = PathBuf::from("fake-claude");
    let env = HashMap::from([("TEST_ENV".into(), "plan".into())]);
    let mut probes = vec![];
    let reads = prepare_with(
        [agent],
        |_| Some(program.clone()),
        |_, _| {},
        |_| env.clone(),
        Some(root.path()),
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, depth| {
            assert_eq!(probe.program, program);
            assert_eq!(probe.env, env);
            assert_eq!(probe.cwd, None);
            assert!(matches!(depth, PlanDepth::Limits));
            let plan = PlanUsage::signed_out(agent, probe.account.clone());
            probes.push((probe.account, probe.dir));
            Some(Box::pin(async move { plan }))
        },
    );

    assert_eq!(
        probes,
        [
            (None, None),
            (Some("a_2".to_owned()), Some(oldest)),
            (Some("a_10".to_owned()), Some(newest))
        ]
    );
    assert_eq!(
        reads.logins(),
        &[
            (agent, None),
            (agent, Some("a_2".to_owned())),
            (agent, Some("a_10".to_owned()))
        ]
    );
}

#[test]
#[cfg(feature = "grok")]
fn on_demand_reads_use_cached_depth_until_live_reads_are_allowed() {
    for allow_live in [false, true] {
        let reads = prepare_with(
            [SessionAgent::Grok],
            |_| Some("fake-grok".into()),
            |_, _| {},
            |_| HashMap::new(),
            None,
            ReadMode::Host {
                allow_live_probe: allow_live,
            },
            |agent, probe, depth| {
                assert!(matches!(
                    (allow_live, depth),
                    (false, PlanDepth::CachedOnly) | (true, PlanDepth::Limits)
                ));
                Some(Box::pin(async move { PlanUsage::signed_out(agent, probe.account) }))
            },
        );
        assert_eq!(reads.logins(), &[(SessionAgent::Grok, None)]);
    }
}

#[test]
fn skips_an_agent_without_a_program() {
    let reads = prepare_with(
        [SessionAgent::Claude, SessionAgent::Codex],
        |agent| (agent == SessionAgent::Codex).then(|| "fake-codex".into()),
        |_, _| {},
        |agent| {
            assert_eq!(agent, SessionAgent::Codex);
            HashMap::new()
        },
        None,
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| {
            assert_eq!(agent, SessionAgent::Codex);
            Some(Box::pin(async move { PlanUsage::signed_out(agent, probe.account) }))
        },
    );
    assert_eq!(reads.logins(), &[(SessionAgent::Codex, None)]);
}

#[tokio::test]
async fn yields_fast_login_while_an_earlier_login_is_pending() {
    let (finish, wait) = oneshot::channel();
    let mut wait = Some(wait);
    let reads = prepare_with(
        [SessionAgent::Claude, SessionAgent::Codex],
        |_| Some("fake-agent".into()),
        |_, _| {},
        |_| HashMap::new(),
        None,
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| {
            let wait = wait.take();
            Some(Box::pin(async move {
                if let Some(wait) = wait {
                    wait.await.expect("release the first probe");
                }
                PlanUsage::signed_out(agent, probe.account)
            }))
        },
    );

    let (_, mut results) = reads.into_parts();
    let (index, plan) = tokio::time::timeout(std::time::Duration::from_secs(1), results.next())
        .await
        .expect("second probe answers while the first waits")
        .expect("second probe result");
    assert_eq!((index, plan.agent), (1, SessionAgent::Codex));

    finish.send(()).expect("first probe still waits");
    let (index, plan) = results.next().await.expect("first probe result");
    assert_eq!((index, plan.agent), (0, SessionAgent::Claude));
    assert!(results.next().await.is_none());
}

#[test]
fn lists_an_account_created_by_the_hook() {
    let root = tempfile::tempdir().expect("temporary accounts root");
    let agent = SessionAgent::Claude;
    let reads = prepare_with(
        [agent],
        |_| Some("fake-claude".into()),
        |root, agent| {
            std::fs::create_dir_all(root.join(agent.as_str()).join("a_1")).expect("create account before listing");
        },
        |_| HashMap::new(),
        Some(root.path()),
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| Some(Box::pin(async move { PlanUsage::signed_out(agent, probe.account) })),
    );

    assert_eq!(reads.logins(), &[(agent, None), (agent, Some("a_1".to_owned()))]);
}

#[test]
fn skips_a_login_when_the_harness_has_no_reader() {
    let reads = prepare_with(
        [SessionAgent::Claude, SessionAgent::Codex],
        |_| Some("fake-agent".into()),
        |_, _| {},
        |_| HashMap::new(),
        None,
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| {
            (agent == SessionAgent::Codex).then(|| {
                let read: PlanFuture = Box::pin(async move { PlanUsage::signed_out(agent, probe.account) });
                read
            })
        },
    );

    assert_eq!(reads.logins(), &[(SessionAgent::Codex, None)]);
}

#[test]
fn probes_a_dangling_link_without_a_directory_and_keeps_its_account() {
    let root = tempfile::tempdir().expect("temporary accounts root");
    let agent = SessionAgent::Claude;
    let missing = root.path().join("missing-profile");
    let account = accounts::link_profile(root.path(), agent, &missing).expect("link to a missing profile");
    let mut probed_accounts = vec![];
    let reads = prepare_with(
        [agent],
        |_| Some("fake-claude".into()),
        |_, _| {},
        |_| HashMap::new(),
        Some(root.path()),
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| {
            assert_eq!(probe.dir, None);
            probed_accounts.push(probe.account.clone());
            Some(Box::pin(async move { PlanUsage::signed_out(agent, probe.account) }))
        },
    );

    assert_eq!(probed_accounts, [None, Some(account.clone())]);
    assert_eq!(reads.logins(), &[(agent, None), (agent, Some(account))]);
}

#[test]
fn host_usage_lists_profiles_discovered_by_the_hook() {
    let root = tempfile::tempdir().expect("accounts folder");
    let profile = root.path().join("claude/a_2");
    let agent = SessionAgent::Claude;
    let reads = prepare_with(
        [agent],
        |_| Some("fake-claude".into()),
        |_, _| std::fs::create_dir_all(&profile).expect("adopt the profile"),
        |_| {
            assert!(profile.is_dir(), "the hook runs before building the environment");
            HashMap::new()
        },
        Some(root.path()),
        ReadMode::Host {
            allow_live_probe: false,
        },
        |agent, probe, _| Some(Box::pin(async move { PlanUsage::signed_out(agent, probe.account) })),
    );
    assert_eq!(reads.logins(), &[(agent, None), (agent, Some("a_2".into()))]);
}

#[test]
fn desktop_usage_changes_only_the_antigravity_probe_depth() {
    let host = ReadMode::Host {
        allow_live_probe: false,
    };
    for agent in SessionAgent::ALL {
        let desktop_depth = ReadMode::DesktopReport.depth(agent);
        if agent == SessionAgent::Antigravity {
            assert!(matches!(desktop_depth, PlanDepth::Report));
            assert!(matches!(host.depth(agent), PlanDepth::Limits));
        } else {
            assert_eq!(
                std::mem::discriminant(&desktop_depth),
                std::mem::discriminant(&host.depth(agent)),
                "{agent:?}",
            );
        }
    }
}
