//! Agents start without the person's `nexus` CLI config. With the switch on, an agent's `NEXUS_CONFIG` names a config
//! of its own, in a folder of its host's ([`DIR`]), which holds no sign-in. So `nexus` run from the agent's shell does
//! not act with the long-lived key that `nexus auth login` saved in `~/.nexus/factory/config.json`: it reads as signed
//! out. The agent keeps what its host hands it for its run (its session key, the built-in server's token).
//!
//! Two switches, both off by default: [`FLAG`] for the desktop app (its window and its background service), and
//! [`HOST_FLAG`] for the headless hosts, `nexus devices serve` and `nexus-host` on a person's own server. A cloud
//! machine needs neither: its host already points every agent's `NEXUS_CONFIG` at a config holding only the session's
//! own agent key.
//!
//! Nexus's own agent is the `nexus` CLI, and keeps its conversations in [`SESSIONS`] beside the config it is given. Its
//! launch first carries its conversation there from beside the CLI's config ([`carry_conversation`]): once, and again
//! only when the CLI's copy changed since (the switch was off meanwhile). The CLI's copy stays, so with the switch off
//! the conversation goes on from there.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::event::SessionAgent;

/// The desktop app's switch: `on`, `1` or `true`. Off, which is the default, agents start with the app's own
/// environment, as before.
pub const FLAG: &str = "NEXUS_DESKTOP_AGENT_EMPTY_CLI_CONFIG";

/// The headless hosts' switch (`nexus devices serve`, `nexus-host` on a person's own server), read as [`FLAG`] is.
pub const HOST_FLAG: &str = "NEXUS_HOST_AGENT_EMPTY_CLI_CONFIG";

/// The agents' folder, in the host's own data folder.
pub const DIR: &str = "agent-cli";

/// The variable the `nexus` CLI reads its config path from.
pub const CONFIG_ENV: &str = nexus_credentials::machine_key::CLI_CONFIG_ENV;

/// The config's file name in the agents' folder. The app never writes it: the CLI reads a missing config as signed out.
pub const FILE: &str = "config.json";

/// The folder beside its config where `nexus __agent --session <id>` keeps the conversation, as `<id>.json`.
pub const SESSIONS: &str = "agent-sessions";

/// Whether [`FLAG`] is on in this process, read once, so every launch of a run agrees.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| flag_on(std::env::var(FLAG).ok().as_deref()))
}

/// Whether [`HOST_FLAG`] is on in this process, read once.
pub fn host_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| flag_on(std::env::var(HOST_FLAG).ok().as_deref()))
}

fn flag_on(value: Option<&str>) -> bool {
    value.is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true"))
}

/// Point an agent's `NEXUS_CONFIG` at [`FILE`] in `dir`, made if missing. For Nexus's own agent, `args` are its launch's
/// (`__agent --session <id>`), and its conversation is carried into `dir` first. A launch without a folder (no data
/// folder on this computer, or one that cannot be made), or whose conversation cannot be carried, keeps `env` as it is.
pub fn apply(env: &mut HashMap<String, String>, args: &[String], agent: SessionAgent, dir: Option<&Path>) {
    let Some(dir) = dir else { return };
    let Some(config) = EmptyConfig::prepare(dir) else {
        return;
    };
    if agent == SessionAgent::Nexus {
        let cli_config = nexus_client::config::default_config_path(&|name| var(env, name));
        let cli_dir = cli_config.parent().unwrap_or(Path::new("."));
        if let Err(error) = carry_conversation(args, cli_dir, dir) {
            eprintln!(
                "nexus: agent CLI config: the conversation could not be carried to {}, so the agent keeps the CLI's \
                 own config: {error}",
                dir.display()
            );
            return;
        }
    }
    config.apply(env);
}

/// The path to a signed-out CLI config, prepared before launch.
pub struct EmptyConfig(String);

impl EmptyConfig {
    /// Make the folder. The CLI treats the missing config file as signed out.
    pub fn prepare(dir: &Path) -> Option<Self> {
        if let Err(error) = std::fs::create_dir_all(dir) {
            eprintln!(
                "nexus: agent CLI config: {} could not be made, so the agent keeps the CLI's own config: {error}",
                dir.display()
            );
            return None;
        }
        Some(Self(dir.join(FILE).to_string_lossy().into_owned()))
    }

    pub(crate) fn apply(self, env: &mut HashMap<String, String>) {
        // Windows compares names without case: a differently cased copy would still reach the agent.
        env.retain(|name, _| !(cfg!(windows) && name.eq_ignore_ascii_case(CONFIG_ENV)));
        env.insert(CONFIG_ENV.into(), self.0);
    }
}

/// `name` in `env`, without case on Windows, as the agent's process would read it.
fn var(env: &HashMap<String, String>, name: &str) -> Option<String> {
    env.get(name).cloned().or_else(|| {
        cfg!(windows)
            .then(|| env.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)))
            .flatten()
            .map(|(_, value)| value.clone())
    })
}

/// The conversation id in Nexus's agent's `args` (`--session <id>`), when it is one the CLI takes: letters, digits, `-`
/// and `_`, at most 128. So it never names a path outside [`SESSIONS`].
fn session_id(args: &[String]) -> Option<&str> {
    let id = args.windows(2).find(|pair| pair[0] == "--session")?[1].as_str();
    let valid =
        !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then_some(id)
}

/// Copy the conversation `args` names from [`SESSIONS`] in `from` (the CLI's config folder) to the one in `to`, when
/// `to` has none or an older one. A fork's `--session` is its source's, so the source is carried and the fork made from
/// it. Nothing to carry (no `--session`, no conversation yet, or the same folder) is no error.
pub fn carry_conversation(args: &[String], from: &Path, to: &Path) -> std::io::Result<()> {
    let Some(id) = session_id(args) else { return Ok(()) };
    let file = format!("{id}.json");
    let source = from.join(SESSIONS).join(&file);
    let target = to.join(SESSIONS).join(&file);
    if source == target {
        return Ok(());
    }
    let source_changed = match std::fs::metadata(&source) {
        Ok(meta) => meta.modified()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if std::fs::metadata(&target)
        .and_then(|meta| meta.modified())
        .is_ok_and(|target_changed| target_changed >= source_changed)
    {
        return Ok(());
    }
    std::fs::create_dir_all(to.join(SESSIONS))?;
    // Copied under another name and renamed into place, so the agent never reads half a conversation.
    let staged = to.join(SESSIONS).join(format!(".{id}.{}.json", std::process::id()));
    let copied = std::fs::copy(&source, &staged).and_then(|_| {
        // The copy is newer than the CLI's, so the next launch does not carry it again.
        std::fs::File::options()
            .write(true)
            .open(&staged)?
            .set_modified(std::time::SystemTime::now().max(source_changed))?;
        std::fs::rename(&staged, &target)
    });
    if copied.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_turned_on() {
        for value in [None, Some(""), Some("0"), Some("off"), Some("yes")] {
            assert!(!flag_on(value), "{value:?}");
        }
        for value in ["on", "1", "true", " On "] {
            assert!(flag_on(Some(value)), "{value}");
        }
    }

    #[test]
    fn a_coding_agent_gets_an_empty_config_and_keeps_its_own_variables() {
        let dir = std::env::temp_dir().join(format!("nexus-agent-cli-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut env = HashMap::from([
            ("NEXUS_API_KEY".to_string(), "nxa_session".to_string()),
            ("NEXUS_MCP_TOKEN".to_string(), "nxa_tools".to_string()),
            (CONFIG_ENV.to_string(), "/home/a/.nexus/factory/config.json".to_string()),
        ]);
        apply(&mut env, &[], SessionAgent::Claude, Some(&dir));
        let config = std::path::PathBuf::from(&env[CONFIG_ENV]);
        assert_eq!(config, dir.join(FILE));
        assert!(dir.is_dir(), "the folder is made");
        assert!(!config.exists(), "nothing is written: the CLI reads it as signed out");
        assert_eq!(env["NEXUS_API_KEY"], "nxa_session");
        assert_eq!(env["NEXUS_MCP_TOKEN"], "nxa_tools");

        // The CLI finds no sign-in there.
        let read = |name: &str| env.get(name).cloned();
        let path = nexus_client::config::default_config_path(&read);
        assert_eq!(path, config);
        assert_eq!(nexus_client::config::load_config(&path, &read).api_key, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_launch_without_a_folder_is_left_alone() {
        let before = HashMap::from([(CONFIG_ENV.to_string(), "/home/a/.nexus/factory/config.json".to_string())]);
        for agent in [SessionAgent::Codex, SessionAgent::Nexus] {
            let mut env = before.clone();
            apply(&mut env, &args("thread-1"), agent, None);
            assert_eq!(env, before, "{agent:?}");
        }
    }

    /// A test's own folder: `cli` holds the person's CLI config folder, `app` the agents' folder.
    struct Folders {
        root: std::path::PathBuf,
        cli: std::path::PathBuf,
        app: std::path::PathBuf,
    }

    impl Folders {
        fn new(name: &str) -> Folders {
            let root = std::env::temp_dir().join(format!("nexus-agent-cli-config-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let folders = Folders {
                cli: root.join("cli"),
                app: root.join("app"),
                root,
            };
            std::fs::create_dir_all(folders.cli.join(SESSIONS)).expect("the CLI's folder");
            folders
        }

        fn env(&self) -> HashMap<String, String> {
            HashMap::from([
                ("NEXUS_API_KEY".to_string(), "nxa_session".to_string()),
                (
                    CONFIG_ENV.to_string(),
                    self.cli.join(FILE).to_string_lossy().into_owned(),
                ),
            ])
        }

        fn cli_conversation(&self, id: &str) -> std::path::PathBuf {
            self.cli.join(SESSIONS).join(format!("{id}.json"))
        }

        fn app_conversation(&self, id: &str) -> std::path::PathBuf {
            self.app.join(SESSIONS).join(format!("{id}.json"))
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn args(id: &str) -> Vec<String> {
        ["__agent", "--session", id].map(String::from).to_vec()
    }

    fn set_changed(path: &Path, at: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(at))
            .expect("time set");
    }

    #[test]
    fn nexus_s_own_agent_gets_an_empty_config_and_its_conversation_with_it() {
        let f = Folders::new("nexus");
        std::fs::write(f.cli_conversation("thread-1"), r#"[{"role":"user","content":"hi"}]"#).expect("written");
        std::fs::write(f.cli_conversation("thread-2"), "[]").expect("written");
        let mut env = f.env();
        apply(&mut env, &args("thread-1"), SessionAgent::Nexus, Some(&f.app));

        assert_eq!(std::path::PathBuf::from(&env[CONFIG_ENV]), f.app.join(FILE));
        assert_eq!(env["NEXUS_API_KEY"], "nxa_session", "it keeps its run's key");
        assert!(!f.app.join(FILE).exists(), "no config is written");
        assert_eq!(
            std::fs::read_to_string(f.app_conversation("thread-1")).expect("carried"),
            r#"[{"role":"user","content":"hi"}]"#
        );
        assert!(f.cli_conversation("thread-1").is_file(), "the CLI's copy stays");
        assert!(
            !f.app_conversation("thread-2").exists(),
            "only the launched conversation is carried"
        );

        // The agent, as the CLI does, finds it beside the config it is given, and no sign-in there.
        let read = |name: &str| env.get(name).cloned();
        let config = nexus_client::config::default_config_path(&read);
        assert_eq!(
            config.parent().map(|dir| dir.join(SESSIONS)),
            Some(f.app.join(SESSIONS))
        );
        assert_eq!(nexus_client::config::load_config(&config, &read).api_key, None);
    }

    #[test]
    fn a_conversation_is_carried_once_and_again_only_after_the_cli_changed_it() {
        let f = Folders::new("again");
        std::fs::write(f.cli_conversation("thread-1"), "[1]").expect("written");
        apply(&mut f.env(), &args("thread-1"), SessionAgent::Nexus, Some(&f.app));
        // The agent goes on in the app's copy; the next launch keeps it.
        std::fs::write(f.app_conversation("thread-1"), "[1,2]").expect("written");
        apply(&mut f.env(), &args("thread-1"), SessionAgent::Nexus, Some(&f.app));
        assert_eq!(
            std::fs::read_to_string(f.app_conversation("thread-1")).expect("read"),
            "[1,2]"
        );

        // With the switch off meanwhile, the CLI's copy went on: it is carried again.
        std::fs::write(f.cli_conversation("thread-1"), "[1,3]").expect("written");
        set_changed(
            &f.cli_conversation("thread-1"),
            std::time::SystemTime::now() + std::time::Duration::from_secs(60),
        );
        apply(&mut f.env(), &args("thread-1"), SessionAgent::Nexus, Some(&f.app));
        assert_eq!(
            std::fs::read_to_string(f.app_conversation("thread-1")).expect("read"),
            "[1,3]"
        );
        // And not a third time.
        std::fs::write(f.app_conversation("thread-1"), "[1,3,4]").expect("written");
        set_changed(
            &f.app_conversation("thread-1"),
            std::time::SystemTime::now() + std::time::Duration::from_secs(120),
        );
        apply(&mut f.env(), &args("thread-1"), SessionAgent::Nexus, Some(&f.app));
        assert_eq!(
            std::fs::read_to_string(f.app_conversation("thread-1")).expect("read"),
            "[1,3,4]"
        );
    }

    #[test]
    fn a_new_conversation_or_an_id_the_cli_refuses_carries_nothing() {
        let f = Folders::new("nothing");
        for launch in [args("thread-new"), args("../escape"), vec!["__agent".to_string()]] {
            let mut env = f.env();
            apply(&mut env, &launch, SessionAgent::Nexus, Some(&f.app));
            assert_eq!(
                std::path::PathBuf::from(&env[CONFIG_ENV]),
                f.app.join(FILE),
                "{launch:?}"
            );
        }
        assert!(!f.app.join(SESSIONS).exists(), "nothing carried");
    }

    #[test]
    fn a_conversation_that_cannot_be_carried_keeps_the_cli_s_config() {
        let f = Folders::new("stuck");
        // A folder where the conversation's file would be: it cannot be copied.
        std::fs::create_dir_all(f.cli_conversation("thread-1")).expect("made");
        let before = f.env();
        let mut env = before.clone();
        apply(&mut env, &args("thread-1"), SessionAgent::Nexus, Some(&f.app));
        assert_eq!(env, before);
        let staged = std::fs::read_dir(f.app.join(SESSIONS)).map_or(0, |entries| entries.count());
        assert_eq!(staged, 0, "no partial copy is left");
    }

    #[test]
    fn only_nexus_carries_a_conversation() {
        let f = Folders::new("no-carry");
        std::fs::write(f.cli_conversation("thread-1"), "[]").expect("written");
        for agent in [SessionAgent::Claude, SessionAgent::Acp] {
            let mut env = f.env();
            apply(&mut env, &args("thread-1"), agent, Some(&f.app));
            assert_eq!(Path::new(&env[CONFIG_ENV]), f.app.join(FILE));
            assert!(!f.app.join(SESSIONS).exists());
        }
    }
}
