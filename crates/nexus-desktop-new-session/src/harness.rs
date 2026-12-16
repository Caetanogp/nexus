//! Whether each agent can run where a new session starts: a remote machine's agents as last read, the words for an
//! agent's readiness, which agents a target offers, and the command that installs one. The app's
//! `workspace/harness.rs` reads the agents and installs Nexus.

use nexus_workbench::api::AgentInfo;
use nexus_workbench::event::SessionAgent;

pub struct RemoteHarness {
    /// The machine the agents were read on.
    pub machine: String,
    /// Its agents, as last read.
    pub agents: Vec<AgentInfo>,
    /// Why the read failed.
    pub error: Option<String>,
    /// A read is running.
    pub checking: bool,
    /// Distinguishes requests when navigation returns to the same server before an earlier reply arrives.
    pub check_started: Option<std::time::Instant>,
}

impl RemoteHarness {
    /// Its first read is still running.
    pub fn waiting(&self) -> bool {
        self.checking && self.agents.is_empty()
    }

    /// Whether a reply read on `machine` at `started` is for this visit.
    pub fn accepts_reply(&self, machine: &str, started: std::time::Instant) -> bool {
        self.machine == machine && self.check_started == Some(started)
    }
}

/// Why an agent can't run sessions where a new session starts, or that it is ready: the model panel's right pane
/// shows it for a row under the models (`missing_agents.rs`).
pub fn readiness(found: Option<&AgentInfo>, where_: &str) -> String {
    match found {
        None => "Checking…".into(),
        Some(info) if info.path.is_none() && info.problem.is_some() => "Installed, but can't run sessions".into(),
        Some(info) if info.path.is_none() => format!("Not installed on {where_}"),
        Some(info) => info.version.as_ref().map_or_else(
            || "Installed".into(),
            |version| format!("Installed v{}", version.trim_start_matches('v')),
        ),
    }
}

/// Whether `agent` can run on the selected target (`remote` = Cloud or a remote server, `false` = this computer).
pub fn offers_agent_on(agent: SessionAgent, remote: bool) -> bool {
    if remote {
        !nexus_workbench::harness::harness(agent).session_features().local_only
    } else {
        agent.supported_on_current_platform()
    }
}

/// The command that installs `agent`: here, or over `ssh` on a server.
pub fn install_command(agent: SessionAgent, gateway: &str, ssh: Option<&str>) -> Option<String> {
    // A coding agent installs with its entry's command; Nexus's own agent from this Gateway's installer.
    use nexus_workbench::event::SessionKind;
    let command = match agent.kind() {
        SessionKind::Coding(coding) if ssh.is_none() => coding.local_install_command().to_string(),
        SessionKind::Coding(coding) => coding.entry().install.command.to_string(),
        SessionKind::Acp => return None,
        SessionKind::Nexus => format!(
            "curl -fsSL {} | bash",
            nexus_workbench::open::shell_quote(&format!("{}/install.sh", gateway.trim_end_matches('/')))
        ),
    };
    Some(match ssh {
        Some(ssh) => format!(
            "ssh -t {} {}",
            nexus_workbench::open::shell_quote(ssh),
            nexus_workbench::open::shell_quote(&command)
        ),
        None => command,
    })
}

#[cfg(test)]
mod tests {
    use super::{RemoteHarness, install_command, readiness};
    use nexus_workbench::{api::AgentInfo, event::SessionAgent};

    #[test]
    fn remote_catalog_waits_only_while_its_initial_read_is_running() {
        let mut snapshot = RemoteHarness {
            machine: "server".into(),
            agents: Vec::new(),
            error: None,
            checking: true,
            check_started: None,
        };
        assert!(snapshot.waiting());
        snapshot.checking = false;
        assert!(!snapshot.waiting(), "an empty successful reply is settled");
        snapshot.error = Some("offline".into());
        assert!(!snapshot.waiting(), "an error is shown instead of an endless loader");
    }

    #[test]
    fn remote_catalog_ignores_replies_for_another_target_or_an_older_visit() {
        let first = std::time::Instant::now();
        let next = first + std::time::Duration::from_millis(1);
        let snapshot = RemoteHarness {
            machine: "server-a".into(),
            agents: Vec::new(),
            error: None,
            checking: true,
            check_started: Some(next),
        };
        assert!(!snapshot.accepts_reply("server-b", next));
        assert!(!snapshot.accepts_reply("server-a", first));
        assert!(snapshot.accepts_reply("server-a", next));
    }

    #[test]
    fn remote_agent_catalog_reads_current_and_older_hosts() {
        let older: AgentInfo =
            serde_json::from_value(serde_json::json!({"agent":"nexus","path":null,"version":null})).unwrap();
        assert_eq!(older.models, None);
        let current: AgentInfo = serde_json::from_value(serde_json::json!({"agent":"claude","path":"/server/claude","version":"1","models":[{"id":"opus","name":"Opus","efforts":["high"],"resolvedId":"opus-5"}]})).unwrap();
        assert_eq!(current.models.unwrap()[0].id, "opus");
    }

    #[test]
    fn remote_install_hints_use_the_selected_server() {
        assert!(install_command(SessionAgent::Acp, "https://gateway", None).is_none());
        assert!(install_command(SessionAgent::Acp, "https://gateway", Some("dev@example")).is_none());
        assert_eq!(
            install_command(SessionAgent::Codex, "https://gateway", Some("dev@example")).expect("built-in installer"),
            "ssh -t 'dev@example' 'npm install -g @openai/codex'"
        );
        assert!(
            install_command(SessionAgent::Nexus, "https://gateway/", Some("dev@example"))
                .expect("Nexus installer")
                .contains("https://gateway/install.sh")
        );
        let info = AgentInfo {
            agent: SessionAgent::Nexus,
            path: None,
            version: None,
            models: None,
            problem: None,
        };
        assert_eq!(readiness(Some(&info), "Build server"), "Not installed on Build server");
    }

    #[test]
    fn readiness_distinguishes_missing_old_and_ready_runtimes() {
        let mut info = AgentInfo {
            agent: SessionAgent::Nexus,
            path: None,
            version: None,
            models: None,
            problem: None,
        };
        assert_eq!(readiness(None, "this computer"), "Checking…");
        assert_eq!(
            readiness(Some(&info), "this computer"),
            "Not installed on this computer"
        );
        info.problem = Some("The JavaScript CLI cannot run sessions".into());
        assert_eq!(
            readiness(Some(&info), "this computer"),
            "Installed, but can't run sessions"
        );
        info.path = Some("/fake/nexus".into());
        info.version = Some("v1.2.3".into());
        assert_eq!(readiness(Some(&info), "this computer"), "Installed v1.2.3");
    }

    #[test]
    fn cloud_and_remote_targets_offer_cloud_capable_agents_including_opencode() {
        use super::offers_agent_on;

        // Cloud / remote targets offer all non-local-only agents regardless of the local OS.
        assert!(offers_agent_on(SessionAgent::Claude, true));
        assert!(offers_agent_on(SessionAgent::Codex, true));
        assert!(offers_agent_on(SessionAgent::Nexus, true));
        assert!(offers_agent_on(SessionAgent::Opencode, true));
        assert!(!offers_agent_on(SessionAgent::Antigravity, true));

        // Local targets match the local platform's support.
        for agent in SessionAgent::ALL {
            assert_eq!(offers_agent_on(agent, false), agent.supported_on_current_platform());
        }
    }
}
