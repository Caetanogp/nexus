use super::{Profiles, SessionAgent};

#[test]
fn report_reads_only_existing_logins_and_normal_probes_adopt_before_listing() {
    let root = tempfile::tempdir().expect("temporary accounts root");
    let agent = SessionAgent::Claude;
    let agent_dir = root.path().join(agent.as_str());
    let existing = agent_dir.join("a_1");
    let discovered = agent_dir.join("a_2");
    std::fs::create_dir_all(existing).expect("create the existing account");
    let reads = |profiles: Profiles| {
        profiles.prepare(
            [agent],
            |_| Some("fake-claude".into()),
            |accounts, installed| {
                assert_eq!(accounts, root.path());
                assert_eq!(installed, agent);
                std::fs::create_dir_all(&discovered).expect("adopt an account");
            },
            |_| Default::default(),
            Some(root.path()),
            false,
        )
    };

    assert_eq!(
        reads(Profiles::Existing).logins(),
        &[(agent, None), (agent, Some("a_1".into()))]
    );
    assert!(!discovered.exists());
    assert_eq!(
        reads(Profiles::Discover).logins(),
        &[(agent, None), (agent, Some("a_1".into())), (agent, Some("a_2".into()))]
    );
    assert!(discovered.is_dir());
}

#[cfg(unix)]
#[tokio::test]
async fn desktop_usage_checks_antigravity_without_installing_browser_launchers() {
    use futures::StreamExt;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().expect("temporary probe home");
    let cache = root.path().join("cache");
    let program = root.path().join("fake-agy");
    std::fs::write(
        &program,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    printf '1.5.23\n'
    exit 0
fi
[ "$*" = "-p /usage --output-format json" ] || exit 22
printf '%s\n' '{"status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Neon","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.80,"reset_time":"2099-01-02T03:04:05Z"}]}]}}}'
"#,
    )
    .expect("write fake agy");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("make fake agy executable");

    let agent = SessionAgent::Antigravity;
    let env = HashMap::from([
        ("HOME".into(), root.path().to_string_lossy().into_owned()),
        ("XDG_CACHE_HOME".into(), cache.to_string_lossy().into_owned()),
    ]);
    let launchers = cache.join("nexus").join("no-browser");
    for profiles in [Profiles::Existing, Profiles::Discover] {
        let (logins, mut running) = profiles
            .prepare(
                [agent],
                |_| Some(program.clone()),
                |_, _| {},
                |_| env.clone(),
                None,
                false,
            )
            .into_parts();
        assert_eq!(logins, [(agent, None)]);
        let (_, plan) = running.next().await.expect("usage reading");
        assert!(plan.signed_in && !plan.limits.is_empty(), "{plan:?}");
        assert_eq!(launchers.exists(), matches!(profiles, Profiles::Discover));
    }
}
