//! Antigravity (`agy`) on this machine: its settings file and `/usage` read, and its launch, which runs only on the
//! person's Google AI plan. What would bill an API key or a cloud project is removed, and it reports no usage to the
//! session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nexus_agents::{Agent, AgentT, Antigravity};
use nexus_providers::{Credential, ProviderError};
use serde_json::Value;

use super::LocalAgentT;
use crate::Login;
use crate::launch::{CredentialEnv, LaunchOptions, after, named_model};

/// Antigravity's settings file under the home folder `home`: `modelProvider` there selects its API-key mode.
pub fn antigravity_settings(home: &Path) -> PathBuf {
    crate::shell::profile_under(Agent::Antigravity, home).join("settings.json")
}

/// Antigravity's shared configuration file under `home` (`~/.gemini/config/config.json`), where `agy acp` reads
/// `userSettings.globalPermissionGrants`.
pub fn antigravity_config(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("config.json")
}

/// Whether Antigravity's settings file under `home` makes `agy` bill an API key, read without running `agy`. A
/// `modelProvider` there does ([`Login::ApiKey`]), and with the key gone it refuses to start rather than use the plan.
/// Without one it uses the person's Google sign-in, which its check reads (`/usage`): `None` here. No home folder
/// (`HOME`, else `USERPROFILE`), or a file that is missing or cannot be read as JSON, is `None` too.
pub fn antigravity_login(home: Option<&str>) -> Option<Login> {
    let home = home.filter(|home| !home.is_empty())?;
    let text = std::fs::read_to_string(antigravity_settings(Path::new(home))).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    settings
        .get("modelProvider")
        .is_some_and(|provider| !provider.is_null())
        .then_some(Login::ApiKey)
}

impl LocalAgentT for Antigravity {
    fn model_catalog<'a>(
        &self,
        _program: &'a std::path::Path,
        _env: &'a HashMap<String, String>,
        _dir: &'a std::path::Path,
    ) -> super::CatalogFuture<'a> {
        Box::pin(async { None })
    }

    /// ACP refuses unlisted IDs. Older versions accept only the Gemini models in their list.
    /// Without a parsed version, the Gemini list may omit models ACP accepts.
    fn models_are_complete(&self, version: Option<&str>) -> bool {
        version.and_then(crate::read_version).is_some()
    }

    fn models<'a>(
        &self,
        program: &'a std::path::Path,
        path: &'a str,
        version: Option<&'a str>,
        env: Option<&'a HashMap<String, String>>,
    ) -> super::ModelFuture<'a> {
        Box::pin(crate::antigravity_models::discover_with_env(
            program, path, version, env,
        ))
    }

    /// [`Login::ApiKey`] when its settings file sets a `modelProvider`.
    fn settled_login(&self, home: Option<&str>) -> Option<Login> {
        antigravity_login(home)
    }

    fn read_status(&self, stdout: &str, _stderr: &str) -> (Login, Option<String>) {
        (crate::read_antigravity_status(stdout), None)
    }

    /// agy's `/usage` names no account.
    fn read_account(&self, _stdout: &str) -> Option<String> {
        None
    }

    /// No Gateway route exists for it, so a caller that skipped `route_supported` still gets the plan's run: the session
    /// it opened with `via: "nexus"` is refused by Gateway, and no call can reach Gateway from here.
    fn launch(&self, options: LaunchOptions) -> (Vec<String>, HashMap<String, String>) {
        let credential = Credential::AgentLogin {
            account_dir: None,
            usage: None,
        };
        self.launch_with_credential(options, credential)
    }

    fn launch_with_credential(
        &self,
        options: LaunchOptions,
        credential: Credential,
    ) -> (Vec<String>, HashMap<String, String>) {
        let mut env = options.env;
        let first = super::route_env(Agent::Antigravity, &credential).apply(&mut env);
        let mut args = after(first, options.args);
        if let Some(model) = options.model.filter(|m| !m.is_empty())
            && named_model(Agent::Antigravity, &args).is_none()
        {
            args.splice(0..0, ["--model".to_string(), model.to_string()]);
        }
        (args, env)
    }

    /// The person's Google sign-in only. Each removed variable makes `agy` bill an API key or a cloud project instead.
    /// The settings file's `modelProvider` does too; `nexus agy` refuses to start while it is set (`settled_login`).
    fn credential_env<'c>(&self, credential: &'c Credential) -> Result<CredentialEnv<'c>, ProviderError> {
        match credential {
            Credential::AgentLogin { .. } => Ok(CredentialEnv {
                set: super::account_dir_env(Agent::Antigravity, credential)
                    .into_iter()
                    .collect(),
                remove: Antigravity.entry().billing.plan_overrides.to_vec(),
                args: Vec::new(),
            }),
            other => Err(ProviderError::NotOffered {
                agent: Agent::Antigravity,
                kind: other.kind(),
            }),
        }
    }

    /// agy's command shells inherit its environment.
    fn shell_variable(&self, _name: &str, _value: &str) -> Option<[String; 2]> {
        None
    }

    fn takes_short_model_flags(&self) -> bool {
        false
    }

    /// `agy` names models by its own ids (`gemini-3.8-flash-high`); no Gateway policy chooses one for it.
    fn provider_model_id(&self, id: &str) -> String {
        id.to_string()
    }

    /// `agy` has no flag that adds to its instructions for one run, and Nexus does not write into its files.
    fn takes_instructions(&self) -> bool {
        false
    }

    fn with_instructions(&self, args: &[String], _text: &str) -> Vec<String> {
        args.to_vec()
    }

    fn takes_recording(&self) -> bool {
        false
    }

    /// Not established for agy: Nexus passes it no prompt to start on.
    fn takes_prompt_argument(&self) -> bool {
        false
    }

    /// The launch refuses `--recording` for it ([`LocalAgentT::takes_recording`]) before this could run.
    fn with_recording(&self, args: &[String], _prompt: &str, _sheet: &Path) -> Vec<String> {
        args.to_vec()
    }

    fn memory(&self, _home: &Path, _repo: &Path) -> std::io::Result<Vec<nexus_agent_memory::NativeEntry>> {
        crate::native_memory::unsupported()
    }

    fn write_memory(&self, _home: &Path, _repo: &Path, _entries: &[nexus_agent_memory::Entry]) -> std::io::Result<()> {
        crate::native_memory::unsupported()
    }

    /// agy keeps each conversation as a SQLite database (`<profile>/conversations/<id>.db`). Its transcript is that
    /// file, and the session log reads its `steps` table.
    fn keeps_transcript(&self) -> bool {
        true
    }

    /// The one conversation created since `since` ([`antigravity_conversation`]). agy files conversations by id, not
    /// by folder, so `cwd` does not narrow them.
    fn newest_conversation(&self, home: &Path, _cwd: &Path, since: SystemTime) -> Option<String> {
        antigravity_conversation(home, since, false)
    }

    fn transcript(&self, home: &Path, _cwd: &Path, id: &str) -> Option<PathBuf> {
        if !is_uuid(id) {
            return None;
        }
        let path = home.join("conversations").join(format!("{id}.db"));
        path.is_file().then_some(path)
    }
}

/// The Antigravity conversation a run used, under its profile folder `profile`: `agy` keeps each one as
/// `<profile>/conversations/<id>.db` (with SQLite's `-wal` and `-journal` files beside it). A new run's is the one
/// database created since `since`, so an `agy` open in another terminal is not taken for it. A run that `continued` an
/// older one, or a file system without creation times, counts the conversations whose files changed since then. None
/// when no conversation or more than one qualifies: a wrong id would resume someone else's conversation.
pub fn antigravity_conversation(profile: &Path, since: SystemTime, continued: bool) -> Option<String> {
    let since = since.checked_sub(super::FILE_CLOCK_SLACK).unwrap_or(since);
    let ids: std::collections::BTreeSet<String> = std::fs::read_dir(profile.join("conversations"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (id, database) = ["", "-wal", "-journal"].iter().find_map(|suffix| {
                let id = name.strip_suffix(suffix)?.strip_suffix(".db")?;
                Some((id.to_string(), suffix.is_empty()))
            })?;
            let meta = entry.metadata().ok()?;
            let at = match (continued, meta.created()) {
                // SQLite makes a `-wal` file anew each time a conversation opens, so for a new one only its database
                // counts.
                (false, Ok(created)) if database => created,
                (false, Ok(_)) => return None,
                _ => meta.modified().ok()?,
            };
            if !is_uuid(&id) {
                return None;
            }
            (meta.is_file() && at >= since).then_some(id)
        })
        .collect();
    let mut ids = ids.into_iter();
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

/// A UUID in its hyphenated form only, as agy names its conversations.
fn is_uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{FILE_CLOCK_SLACK, local};

    #[test]
    fn antigravity_conversation_is_the_one_file_changed_since_the_run_began() -> std::io::Result<()> {
        let profile = std::env::temp_dir().join(format!("nexus-agy-conversations-{}", uuid::Uuid::new_v4()));
        let folder = profile.join("conversations");
        assert_eq!(antigravity_conversation(&profile, SystemTime::now(), false), None);
        std::fs::create_dir_all(&folder)?;
        let older = "11111111-1111-4111-8111-111111111111";
        std::fs::write(folder.join(format!("{older}.db")), b"")?;
        // Written before `since` by more than the clock slack, so it is never this run's.
        std::thread::sleep(FILE_CLOCK_SLACK * 2);
        let since = SystemTime::now();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(antigravity_conversation(&profile, since, false), None);
        let id = "0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d";
        std::fs::write(folder.join(format!("{id}.db")), b"")?;
        // Its SQLite files are the same conversation; a name that is not a conversation id is none.
        std::fs::write(folder.join(format!("{id}.db-wal")), b"")?;
        std::fs::write(folder.join("notes.db"), b"")?;
        // An `agy` in another terminal writes to an older conversation meanwhile.
        std::fs::write(folder.join(format!("{older}.db-wal")), b"")?;
        let created = antigravity_conversation(&profile, since, false);
        let changed = antigravity_conversation(&profile, since, true);
        // A file system without creation times counts changes, and then the two cannot be told apart.
        if std::fs::metadata(folder.join(format!("{id}.db")))?.created().is_ok() {
            assert_eq!(created.as_deref(), Some(id));
        } else {
            assert_eq!(created, None);
        }
        assert_eq!(changed, None);
        // Its transcript is its database; an id with no database, or that is not an id, has none.
        let agy = local(Agent::Antigravity);
        assert_eq!(
            agy.transcript(&profile, Path::new("."), id),
            Some(folder.join(format!("{id}.db")))
        );
        assert_eq!(
            agy.transcript(&profile, Path::new("."), "7f2c1d9e-3b4a-4c5d-8e6f-0a1b2c3d4e5f"),
            None
        );
        assert_eq!(agy.transcript(&profile, Path::new("."), "../notes"), None);
        std::fs::write(folder.join("7f2c1d9e-3b4a-4c5d-8e6f-0a1b2c3d4e5f.db"), b"")?;
        assert_eq!(antigravity_conversation(&profile, since, false), None);
        let _ = std::fs::remove_dir_all(&profile);
        Ok(())
    }
}
