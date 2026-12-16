//! The host reads a plan on the sign-in its sessions use: on a cloud machine, the one the app wrote to `agent.env`.

use super::*;

const TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

fn base() -> HashMap<String, String> {
    HashMap::from([
        ("HOME".to_string(), "/home/me".to_string()),
        ("ANTHROPIC_API_KEY".to_string(), "sk-ant-api-elsewhere".to_string()),
    ])
}

#[test]
fn claudes_plan_probe_signs_in_as_a_plan_launch_does() {
    let dir = tempfile::tempdir().expect("host folder");
    let files = AgentFiles::new(dir.path().to_path_buf());

    // No sign-in in agent.env: the machine's own login, without what bills elsewhere.
    let env = plan_env(SessionAgent::Claude, base(), &files);
    assert_eq!(env.get(TOKEN), None);
    assert_eq!(env.get("ANTHROPIC_API_KEY"), None);
    assert_eq!(env.get("HOME").map(String::as_str), Some("/home/me"));

    // The app wrote the person's Claude sign-in: the probe reads that account.
    nexus_client::config::write_private(&dir.path().join("agent.env"), format!("{TOKEN}=plan-a\n").as_bytes())
        .expect("agent.env");
    let env = plan_env(SessionAgent::Claude, base(), &files);
    assert_eq!(env.get(TOKEN).map(String::as_str), Some("plan-a"));
    assert_eq!(env.get("ANTHROPIC_API_KEY"), None);

    // The sign-in is Claude's alone.
    assert_eq!(plan_env(SessionAgent::Codex, base(), &files).get(TOKEN), None);
}
