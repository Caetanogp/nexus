use super::*;

use nexus_workbench::event::SessionAgent;

const FAKE: &str = "second-account";

fn account(id: &str, token: Option<&str>) -> PlanAccount {
    PlanAccount {
        agent: SessionAgent::Claude,
        id: id.into(),
        token: token.map(String::from),
    }
}

/// The mode bits (`0o777`). None on Windows, which has no modes.
fn mode(path: &Path) -> Option<u32> {
    crate::files::permission_bits(&std::fs::metadata(path).expect("metadata")).map(|mode| mode & 0o777)
}

/// `mode` as Unix gives it; None on Windows.
fn unix(mode: u32) -> Option<u32> {
    cfg!(unix).then_some(mode)
}

#[test]
fn writes_each_token_private_and_removes_only_what_is_named() {
    let dir = tempfile::tempdir().expect("host folder");
    let root = dir.path();
    let report = apply(
        root,
        &[account("c_1", Some(FAKE)), account("c_2", Some(" other-fake\n"))],
    );
    assert_eq!(report, serde_json::json!({ "c_1": "written", "c_2": "written" }));
    assert!(!report.to_string().contains(FAKE));
    let folder = root.join("accounts/claude/c_1");
    let file = folder.join(AGENT_ENV_FILE);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the sign-in"),
        format!("CLAUDE_CODE_OAUTH_TOKEN={FAKE}\n")
    );
    assert_eq!((mode(&folder), mode(&file)), (unix(0o700), unix(0o600)));
    assert_eq!(mode(&root.join("accounts")), unix(0o700));
    assert_eq!(files(root).len(), 2);

    let report = apply(root, &[account("c_1", None), account("c_9", None)]);
    assert_eq!(report, serde_json::json!({ "c_1": "removed", "c_9": "none" }));
    assert!(!folder.exists());
    assert_eq!(files(root), vec![root.join("accounts/claude/c_2/agent.env")]);
}

#[test]
fn refuses_an_id_that_is_no_account_a_token_with_a_line_break_and_an_agent_with_no_plan_here() {
    let dir = tempfile::tempdir().expect("host folder");
    let codex = PlanAccount {
        agent: SessionAgent::Codex,
        ..account("c_3", Some(FAKE))
    };
    let report = apply(
        dir.path(),
        &[
            account("../../x", Some(FAKE)),
            account("a_1", None),
            account("c_2", Some("one\nGH_TOKEN=two")),
            codex,
        ],
    );
    assert_eq!(
        report,
        serde_json::json!({ "../../x": "refused", "a_1": "refused", "c_2": "refused", "c_3": "refused" })
    );
    assert!(!dir.path().join("accounts").exists());
}
