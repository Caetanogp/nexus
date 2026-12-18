//! The coding agents Nexus launches. Each agent is a type of its own ([`Claude`], [`Codex`], [`Antigravity`]), and the
//! closed [`Agent`] enum names them in ids, serde and dispatch. Each agent's type implements [`AgentT`], which gives
//! its plain facts, its [`AgentEntry`].
//!
//! A session's agent is the workbench's `SessionAgent` (`nexus-workbench/src/event.rs`). It adds Nexus's own agent,
//! which only sessions run.
//!
//! A domain crate defines its own trait the same way, implements it for each agent's type, and reaches the
//! implementation with [`of!`]. A new variant then fails every domain's `of!` until that domain implements its trait
//! for the new type. Each agent is one file under `src/agents/`; copy the nearest sibling to add one.

mod agents;
mod entry;

pub use agents::{Antigravity, Claude, Codex, Grok, Opencode};
pub use entry::{AgentEntry, Billing, GatewayBinding, Identity, Install, Platform, Profile, Session, SignIn};

use serde::{Deserialize, Serialize};

/// Declares the agents from one list: the [`Agent`] enum, [`Agent::ALL`] in the list's order, and the [`of!`] macro
/// with one arm per agent. Each name is both a variant and the agent's type in `agents/`, so no list can leave one
/// out. The leading `$` is passed in as a token, so this macro can write the metavariables of the `of!` it declares.
/// A `#[cfg(...)]` before a name applies to its place in [`Agent::ALL`] only: the variant, its type and its `of!` arm
/// stay, so stored rows and every domain's dispatch still name it.
macro_rules! agents {
    ($d:tt $($(#[$listed:meta])* $agent:ident,)+) => {
        /// A coding agent, as `nexus <agent>` names it. Its id ([`Agent::as_str`]) names it in the API, in policies,
        /// in sessions and in stored rows, and serde writes the same id. A session's agent is the workbench's
        /// `SessionAgent` (`nexus-workbench/src/event.rs`). It adds Nexus's own agent, which only sessions run.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum Agent {
            $($agent,)+
        }

        impl Agent {
            /// Every agent this build offers, in the order Gateway's catalog lists them. [`Agent::parse`],
            /// [`Agent::from_command`], [`Agent::ids`] and [`Agent::commands`] read this list, so an agent left out of it
            /// is not offered, listed or launched.
            pub const ALL: [Agent; [$($(#[$listed])* stringify!($agent)),+].len()] = [$($(#[$listed])* Agent::$agent),+];
        }

        /// The value of a domain's trait for an agent: `of!(agent, dyn GatewayAgent)` is the
        /// `&'static dyn GatewayAgent` of the agent's type. This crate's own trait is [`AgentT`]; a domain crate
        /// defines its trait the same way. The trait must be object safe, and it needs `Sync` as a supertrait, as
        /// `AgentT` has: the value is a `&'static` that Gateway holds across an `.await`. It does not build until the
        /// trait is implemented for every agent's type, and the error names the missing one.
        #[macro_export]
        macro_rules! of {
            ($d value:expr, dyn $d trait:path) => {
                match $d value {
                    $($d crate::Agent::$agent => &$d crate::$agent as &'static dyn $d trait,)+
                }
            };
        }
    };
}

agents! { $
    Claude,
    Codex,
    Antigravity,
    Opencode,
    // Desktop and the CLI enable the `grok` feature by default.
    #[cfg(feature = "grok")]
    Grok,
}

/// The trait every coding agent's type implements in this crate (`src/agents/<agent>.rs`): it gives that agent's
/// entry. The closed enum that names the agents is [`Agent`]. Each domain crate defines its own trait the same way,
/// implements it for each agent's type, and reaches it with [`of!`].
pub trait AgentT: Sync {
    fn entry(&self) -> &'static AgentEntry;
}

/// The optional comma-separated list of Nexus CLI commands a client supports for agent setup.
pub const AGENT_LAUNCHERS_HEADER: &str = "x-nexus-agent-launchers";

impl Agent {
    pub fn entry(self) -> &'static AgentEntry {
        of!(self, dyn AgentT).entry()
    }

    /// The installer to show a person setting up this machine.
    pub fn local_install_command(self) -> &'static str {
        self.install_command_on(Platform::current())
    }

    /// The installer to show a person, to copy into their own terminal. The app runs [`Self::local_install_command`]
    /// itself; on Windows that one is written for `cmd.exe` (`^|`), which PowerShell does not read. This one has the
    /// vendor's quoted form, which works typed into either.
    pub fn copy_install_command(self) -> &'static str {
        self.copy_install_command_on(Platform::current())
    }

    fn copy_install_command_on(self, platform: Option<Platform>) -> &'static str {
        match (self, platform) {
            (Self::Claude, Some(Platform::Windows)) => {
                "powershell -NoProfile -ExecutionPolicy Bypass -Command \"irm https://claude.ai/install.ps1 | iex\""
            }
            (Self::Codex, Some(Platform::Windows)) => {
                "powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\""
            }
            _ => self.install_command_on(platform),
        }
    }

    fn install_command_on(self, platform: Option<Platform>) -> &'static str {
        match (self, platform) {
            // Grok 1.0.92, Getting Started, "Windows (PowerShell)": https://docs.x.ai/build/overview
            (Self::Grok, Some(Platform::Windows)) => "irm https://x.ai/cli/install.ps1 | iex",
            // Windows runs a command in `cmd.exe` (`/C`), where `|` pipes to a program, not to PowerShell: each
            // command below starts `powershell` itself and escapes the pipe (`^|`) for `cmd.exe`.
            // Claude Code, "Install on native Windows", "Windows PowerShell": https://code.claude.com/docs/en/setup
            (Self::Claude, Some(Platform::Windows)) => {
                "powershell -NoProfile -ExecutionPolicy Bypass -Command irm https://claude.ai/install.ps1 ^| iex"
            }
            // Codex's own installer: it needs no Node.js, unlike `npm install -g @openai/codex`, which stays the
            // command for a server (`Install::command`). `CODEX_NON_INTERACTIVE` skips its "Start Codex now?" question.
            // https://github.com/openai/codex, "Quickstart"
            (Self::Codex, Some(Platform::Windows)) => concat!(
                "set CODEX_NON_INTERACTIVE=true&& powershell -NoProfile -ExecutionPolicy Bypass -Command ",
                "irm https://chatgpt.com/codex/install.ps1 ^| iex"
            ),
            (Self::Codex, _) => "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=true sh",
            _ => self.entry().install.command,
        }
    }

    /// The agent named `id` (`claude`).
    pub fn parse(id: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|agent| agent.as_str() == id)
    }

    pub fn as_str(self) -> &'static str {
        self.entry().identity.id
    }

    /// Every agent's id, joined by `sep` (`claude|codex`), for help and messages.
    pub fn ids(sep: &str) -> String {
        Agent::ALL.map(Agent::as_str).join(sep)
    }

    /// Its command: `nexus <command>` starts it, as the person types the program without Nexus (`agy`, so `nexus agy`).
    /// The id stays its name everywhere else: in the API, in sessions and in its variables.
    pub fn command(self) -> &'static str {
        self.entry().identity.executable
    }

    /// The agent `nexus <word>` starts. `nexus antigravity` starts nothing: its command is `agy`.
    pub fn from_command(word: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|agent| agent.command() == word)
    }

    /// The agent named by its id or its command, where a person may type either (`nexus agents use agy …`).
    pub fn parse_named(text: &str) -> Option<Agent> {
        Agent::parse(text).or_else(|| Agent::from_command(text))
    }

    /// The commands this build can launch, joined by `sep` (`claude|codex|agy`).
    pub fn commands(sep: &str) -> String {
        Agent::ALL
            .into_iter()
            .filter(|agent| agent.entry().session.has_cli_launcher())
            .map(Agent::command)
            .collect::<Vec<_>>()
            .join(sep)
    }

    /// The commands of the agents a client sets up on the person's machine, joined by `sep`
    /// (`claude,codex,agy,opencode`): the value of [`AGENT_LAUNCHERS_HEADER`]. Gateway answers an agent's access row
    /// only to a client that names its command, so a client names every agent it can set up, not only the ones it
    /// launches.
    ///
    /// An agent counts when Nexus supports a local session on a platform ([`Session::platforms`]), and the client sets
    /// it up with a launcher ([`Session::has_cli_launcher`]) or through a provider the person configures in Nexus itself
    /// ([`Billing::configured_provider`]). OpenCode is both: `nexus opencode` launches it, and Desktop sets it up on
    /// its own page. [`Agent::commands`] stays launchers only, for the CLI's help and `nexus agents use`.
    pub fn setup_commands(sep: &str) -> String {
        Agent::ALL
            .into_iter()
            .filter(|agent| sets_up_locally(agent.entry()))
            .map(Agent::command)
            .collect::<Vec<_>>()
            .join(sep)
    }
}

/// Whether a client sets this agent up on the person's machine: a local session it launches, or one it runs through a
/// provider the person configures in Nexus. See [`Agent::setup_commands`].
pub fn sets_up_locally(entry: &AgentEntry) -> bool {
    !entry.session.platforms.is_empty() && (entry.session.cli_launcher || entry.billing.configured_provider.is_some())
}

/// Its id, as the API and sessions name it. Its command is [`Agent::command`].
impl std::fmt::Display for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each variant's place in [`Agent::ALL`]. `agents!` writes `ALL` from the enum's own list; this pins the order
    /// Gateway's catalog lists them in. The match lists every variant, so a new one does not build here until it has a
    /// place.
    fn place(agent: Agent) -> usize {
        match agent {
            Agent::Claude => 0,
            Agent::Codex => 1,
            Agent::Antigravity => 2,
            Agent::Opencode => 3,
            Agent::Grok => 4,
        }
    }

    #[test]
    fn grok_installer_matches_the_local_shell() {
        assert_eq!(
            Agent::Grok.install_command_on(Some(Platform::Windows)),
            "irm https://x.ai/cli/install.ps1 | iex"
        );
        for platform in [Platform::MacOs, Platform::Linux] {
            assert_eq!(
                Agent::Grok.install_command_on(Some(platform)),
                "curl -fsSL https://x.ai/cli/install.sh | bash"
            );
        }
    }

    #[test]
    fn windows_installs_run_in_cmd_not_bash() {
        for agent in [Agent::Claude, Agent::Codex] {
            let windows = agent.install_command_on(Some(Platform::Windows));
            assert_ne!(windows, agent.install_command_on(Some(Platform::MacOs)), "{agent}");
            assert!(windows.contains("powershell "), "{windows}");
            assert!(!windows.contains("curl") && !windows.contains("bash"), "{windows}");
            // `cmd.exe` would pipe a bare `|` into a program named `iex`.
            assert!(
                windows.contains("^| iex") && !windows.replace("^|", "").contains('|'),
                "{windows}"
            );
        }
        assert_eq!(
            Agent::Claude.install_command_on(Some(Platform::Linux)),
            "curl -fsSL https://claude.ai/install.sh | bash"
        );
    }

    #[test]
    fn the_command_to_copy_has_no_cmd_escape_and_the_one_the_app_runs_is_unchanged() {
        for agent in [Agent::Claude, Agent::Codex] {
            let copy = agent.copy_install_command_on(Some(Platform::Windows));
            // Typed into PowerShell or cmd, the pipe is inside the quotes.
            assert!(
                !copy.contains('^') && copy.contains("\"irm https://") && copy.ends_with("| iex\""),
                "{copy}"
            );
            assert!(agent.install_command_on(Some(Platform::Windows)).contains("^| iex"));
            for platform in [Platform::MacOs, Platform::Linux] {
                assert_eq!(
                    agent.copy_install_command_on(Some(platform)),
                    agent.install_command_on(Some(platform))
                );
            }
        }
    }

    #[test]
    fn codex_installs_without_node_on_this_computer() {
        for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
            assert!(!Agent::Codex.install_command_on(Some(platform)).contains("npm"));
        }
    }

    #[test]
    fn all_lists_every_variant() {
        let places: Vec<usize> = Agent::ALL.map(place).to_vec();
        assert_eq!(places, (0..Agent::ALL.len()).collect::<Vec<_>>());
        assert_eq!(Agent::ALL[place(Agent::Antigravity)], Agent::Antigravity);
    }

    /// An agent's serde value, its id, its text and its parse are one string, and each reads back as the agent.
    #[test]
    fn serde_value_is_the_id_parse_reads() {
        for agent in Agent::ALL {
            let id = agent.as_str();
            assert_eq!(serde_json::to_value(agent).expect("serializes"), serde_json::json!(id));
            assert_eq!(
                serde_json::from_value::<Agent>(serde_json::json!(id)).expect("deserializes"),
                agent
            );
            assert_eq!(Agent::parse(id), Some(agent));
            assert_eq!(agent.to_string(), id);
        }
        assert_eq!(
            Agent::ALL.map(Agent::as_str),
            [
                "claude",
                "codex",
                "antigravity",
                "opencode",
                #[cfg(feature = "grok")]
                "grok"
            ]
        );
    }

    /// A command reads back as its agent, and so does either name where a person may type one.
    #[test]
    fn commands_read_back_as_their_agents() {
        for agent in Agent::ALL {
            assert_eq!(Agent::from_command(agent.command()), Some(agent));
            assert_eq!(Agent::parse_named(agent.command()), Some(agent));
            assert_eq!(Agent::parse_named(agent.as_str()), Some(agent));
        }
        assert_eq!(Agent::from_command("antigravity"), None);
        assert_eq!(Agent::parse_named("cursor"), None);
        assert_eq!(Agent::parse_named("cursor-agent"), None);
        #[cfg(feature = "grok")]
        {
            assert_eq!(Agent::ids("|"), "claude|codex|antigravity|opencode|grok");
            assert_eq!(Agent::commands("|"), "claude|codex|agy|opencode|grok");
        }
        #[cfg(not(feature = "grok"))]
        {
            assert_eq!(Agent::ids("|"), "claude|codex|antigravity|opencode");
            assert_eq!(Agent::commands("|"), "claude|codex|agy|opencode");
            assert_eq!(Agent::setup_commands("|"), "claude|codex|agy|opencode");
            assert_eq!(Agent::parse("grok"), None);
            assert_eq!(Agent::from_command("grok"), None);
        }
    }

    /// A client names every agent it sets up, so the header lists the launchers and OpenCode, which Desktop also sets up
    /// through a provider the person configures in Nexus.
    #[test]
    fn setup_commands_list_the_agents_a_client_sets_up() {
        let setup_text = Agent::setup_commands("|");
        let launcher_text = Agent::commands("|");
        let setup: Vec<&str> = setup_text.split('|').collect();
        let launchers: Vec<&str> = launcher_text.split('|').collect();
        assert!(setup.contains(&Agent::Opencode.command()));
        // Every launcher, then OpenCode, in the order the catalog lists them, each named once.
        let mut expected: Vec<&str> = Vec::new();
        for agent in Agent::ALL {
            let command = agent.command();
            if launchers.contains(&command) || agent == Agent::Opencode {
                assert!(!expected.contains(&command), "{command} twice");
                expected.push(command);
            }
        }
        assert_eq!(setup, expected);
        // The rule: a local session, and a way to set the agent up.
        let mut no_session = *Agent::Opencode.entry();
        no_session.session.platforms = &[];
        assert!(!sets_up_locally(&no_session), "no local session, nothing to set up");
        assert!(sets_up_locally(Agent::Opencode.entry()));
        let mut through_a_provider = *Agent::Antigravity.entry();
        through_a_provider.session.cli_launcher = false;
        assert!(!sets_up_locally(&through_a_provider));
        through_a_provider.billing.configured_provider = Some("A provider");
        assert!(sets_up_locally(&through_a_provider));
    }

    /// Each agent's entry states every field in its own file, at every level: no struct update (`..CLAUDE_CODE`), no
    /// `Default`, no entry or part copied from another (`static X: AgentEntry = CODEX;`, `identity: CODEX_IDENTITY,`).
    /// Each part is a literal of its own (`identity: Identity {`), once. A new field then fails to build until each agent
    /// decides it.
    #[test]
    fn every_entry_states_every_field() {
        const PARTS: [(&str, &str); 6] = [
            ("identity", "Identity"),
            ("install", "Install"),
            ("sign_in", "SignIn"),
            ("billing", "Billing"),
            ("profile", "Profile"),
            ("session", "Session"),
        ];
        let types = [
            "AgentEntry",
            "Identity",
            "Install",
            "SignIn",
            "Billing",
            "Profile",
            "Session",
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agents");
        let mut read = 0;
        for file in std::fs::read_dir(&dir).expect("src/agents") {
            let path = file.expect("an entry").path();
            let source = std::fs::read_to_string(&path).expect("readable");
            read += 1;
            let mut parts = [0; PARTS.len()];
            for line in source.lines().map(str::trim).filter(|line| !line.starts_with("//")) {
                let update = line.starts_with("..") || line.contains("{ ..") || line.contains(", ..");
                let copied = types
                    .iter()
                    .any(|ty| line.contains(&format!(": {ty} =")) && !line.contains(&format!(": {ty} = {ty} {{")));
                assert!(
                    !update && !copied && !line.contains("Default"),
                    "{}: {line}",
                    path.display()
                );
                for (count, (field, ty)) in parts.iter_mut().zip(PARTS) {
                    if line.starts_with(&format!("{field}:")) {
                        assert_eq!(line, format!("{field}: {ty} {{"), "{}", path.display());
                        *count += 1;
                    }
                }
            }
            assert_eq!(parts, [1; PARTS.len()], "each part once in {}", path.display());
        }
        // Grok keeps its file without the `grok` feature, which only leaves it out of `ALL`.
        let agents = Agent::ALL.len() + usize::from(!cfg!(feature = "grok"));
        assert_eq!(read, agents, "one file per agent in {}", dir.display());
    }
}
