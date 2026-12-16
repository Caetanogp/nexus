//! `host_provision`: what the desktop app puts on a cloud machine once
//! per connection through Gateway. It carries what the SSH start's PREPARE script carried: the agents' credentials
//! (`agent.env`), their MCP servers (`mcp.json`), the block of instructions in each agent's instructions file
//! ([`crate::cloud_agent::CloudAgent::instructions`]), git's name and email, and the person's GitHub token. The app
//! builds it and the host applies it (nexus-host's `provision`). The call is idempotent.
//!
//! `{ "github": { "token", "name", "email" } | null, "agentEnv", "mcp", "instructions" }`:
//!
//! - `agentEnv`: the file's text. An empty text removes the file. Null keeps the file as it is: a device without the
//!   Claude token must not remove the one another device wrote.
//! - `mcp`: the file's text. Null removes the file.
//! - `instructions`: the block's Markdown. Null removes the block.
//! - `github.token`: null leaves the machine's `gh` sign-in as it is. `name` and `email` go to git's global config.
//! - `gitCredential`: true (sent only then) asks the host to keep the token off the machine's disk when Gateway gave
//!   the machine a push grant: no `gh auth login`, git asks the host's own helper, which gets a short-lived token from
//!   Gateway for each push. A machine without a push grant signs `gh` in as before. An older host ignores it.
//! - `personal`: the person's own instructions and skills ([`crate::personal_files`]), sent only then. Null leaves
//!   the machine's copy as it is.
//! - `planAccounts` (sent only with something to say): `[{ "agent", "id", "token" }]`, the extra plan accounts the
//!   person picked for a session on this machine ([`PlanAccount`]). Each token goes to the account's own private file.
//!   A null token removes the account. Accounts not named stay, because another device may have sent them. The report
//!   names each id under [`PLAN_ACCOUNTS_REPORT`]; an older host reports none.

use serde::{Deserialize, Serialize};

use crate::event::SessionAgent;

/// The host call's name.
pub const CALL: &str = "host_provision";

/// `host_memory`: a new cloud session's read-only copy of the person's notes (`nexus_agent_memory::CloudNotes`,
/// `{ "notes", "leftOut" }`). The app sends it once the machine is connected, before the session takes its first
/// message. While shared memory or the project's Memory is off the copy is empty. The host keeps it in its folder; an
/// empty copy removes it. The call is idempotent.
pub const MEMORY_CALL: &str = "host_memory";

/// `host_memory_changes`: a cloud session's note changes made while no app was connected, one at a time and oldest
/// first (`nexus_agent_memory::QueuedChange`). `{ "done": <id> | null }` removes the change the app is done with and
/// answers `{ "scope", "next": <change> | null }`. `scope` is the machine's organization (`<gateway>|<org>`). The app
/// asks at each connect, before it sends a fresh copy. An older host does not know the call.
pub const MEMORY_CHANGES_CALL: &str = "host_memory_changes";

/// The first line of the app's block in an agent's instructions file. The rest of the file is the person's.
pub const BLOCK_BEGIN: &str =
    "<!-- nexus-cloud:begin. Written by the Nexus app on every connect: changes inside this block are replaced. -->";
/// Its last line.
pub const BLOCK_END: &str = "<!-- nexus-cloud:end -->";

/// The call's arguments.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostProvision {
    #[serde(default)]
    pub github: Option<Github>,
    #[serde(default)]
    pub agent_env: Option<String>,
    #[serde(default)]
    pub mcp: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    /// Keep the GitHub token off the disk of a machine that has a push grant (the module's `gitCredential`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub git_credential: bool,
    /// The person's own instructions and skills from this computer ([`crate::personal_files`]). Sent only then: null
    /// leaves what an earlier connect wrote, and every agent with nothing removes it. An older host ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal: Option<crate::personal_files::PersonalFiles>,
    /// The extra plan accounts picked for this machine's sessions (the module's `planAccounts`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_accounts: Vec<PlanAccount>,
}

/// The report's field for [`HostProvision::plan_accounts`]: `{ "<id>": "written" | "removed" | "none" | "failed" |
/// "refused" }`.
pub const PLAN_ACCOUNTS_REPORT: &str = "planAccounts";

/// An extra plan account on a cloud machine ([`crate::accounts`]'s token account).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanAccount {
    pub agent: SessionAgent,
    /// [`crate::accounts::token_id`].
    pub id: String,
    /// The account's plan sign-in. None removes the account from the machine.
    #[serde(default)]
    pub token: Option<String>,
}

/// The person's GitHub sign-in and git identity.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Github {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

/// `Some(..)` for a value that is there, so a secret never reaches a log through `{:?}`.
fn presence(value: &Option<String>) -> Option<&'static str> {
    value.as_ref().map(|_| "..")
}

/// Says which parts are there, never their values: `agent_env` holds tokens, `mcp` server secrets.
impl std::fmt::Debug for HostProvision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostProvision")
            .field("github", &self.github)
            .field("agent_env", &presence(&self.agent_env))
            .field("mcp", &presence(&self.mcp))
            .field("instructions", &presence(&self.instructions))
            .field("git_credential", &self.git_credential)
            .field("personal", &self.personal)
            .field("plan_accounts", &self.plan_accounts)
            .finish()
    }
}

/// The token shows only as there or not.
impl std::fmt::Debug for PlanAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanAccount")
            .field("agent", &self.agent)
            .field("id", &self.id)
            .field("token", &presence(&self.token))
            .finish()
    }
}

/// The token shows only as there or not.
impl std::fmt::Debug for Github {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Github")
            .field("token", &presence(&self.token))
            .field("name", &self.name)
            .field("email", &self.email)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn debug_never_shows_the_token_or_the_agent_env() {
        let provision = HostProvision {
            github: Some(Github {
                token: Some("tok_secret".into()),
                name: Some("Ada".into()),
                email: None,
            }),
            agent_env: Some("CLAUDE_CODE_OAUTH_TOKEN=env_secret\n".into()),
            mcp: Some("{\"key\":\"mcp_secret\"}".into()),
            instructions: None,
            git_credential: false,
            personal: None,
            plan_accounts: vec![PlanAccount {
                agent: SessionAgent::Claude,
                id: "c_7".into(),
                token: Some("account_secret".into()),
            }],
        };
        let shown = format!("{provision:?}");
        for secret in ["tok_secret", "env_secret", "mcp_secret", "account_secret"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("Ada"), "{shown}");
    }

    #[test]
    fn reads_the_contracts_shape() {
        let read: HostProvision = serde_json::from_value(json!({
            "github": { "token": "gho_1", "name": "Ada", "email": "ada@example.com" },
            "agentEnv": "CLAUDE_CODE_OAUTH_TOKEN=x\n",
            "mcp": null,
            "instructions": "# Hi",
        }))
        .unwrap_or_default();
        assert_eq!(read.github.and_then(|g| g.token).as_deref(), Some("gho_1"));
        assert_eq!(read.agent_env.as_deref(), Some("CLAUDE_CODE_OAUTH_TOKEN=x\n"));
        assert_eq!(read.mcp, None);
        let empty: HostProvision = serde_json::from_value(json!({ "github": null })).unwrap_or_default();
        assert_eq!(empty, HostProvision::default());
        assert_eq!(
            serde_json::to_value(HostProvision::default()).unwrap_or_default(),
            json!({ "github": null, "agentEnv": null, "mcp": null, "instructions": null })
        );
        let personal: HostProvision = serde_json::from_value(json!({
            "personal": { "agents": [{ "agent": "claude", "instructions": "Mine", "skills": [
                { "path": "a/SKILL.md", "text": "A" }
            ] }] },
        }))
        .unwrap_or_default();
        let agents = personal.personal.map(|p| p.agents).unwrap_or_default();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].instructions.as_deref(), Some("Mine"));
        assert_eq!(agents[0].skills[0].path, "a/SKILL.md");
        let helper: HostProvision = serde_json::from_value(json!({ "gitCredential": true })).unwrap_or_default();
        assert!(helper.git_credential);
        assert_eq!(
            serde_json::to_value(helper).unwrap_or_default()["gitCredential"],
            json!(true)
        );
        let accounts = json!([{ "agent": "claude", "id": "c_7", "token": "t" }, { "agent": "claude", "id": "c_8", "token": null }]);
        let picked: HostProvision = serde_json::from_value(json!({ "planAccounts": accounts })).unwrap_or_default();
        assert_eq!(picked.plan_accounts.len(), 2);
        assert_eq!(
            serde_json::to_value(picked).unwrap_or_default()["planAccounts"],
            accounts
        );
    }
}
