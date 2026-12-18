//! Grok uses the person's own login. Model selection for ACP stays in the session protocol.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nexus_agents::{Agent, Grok};
use nexus_providers::{Credential, ProviderError};

use super::{CatalogFuture, LocalAgentT, ModelFuture};
use crate::Login;
use crate::launch::{CredentialEnv, LaunchOptions};

/// Whether `grok login` left a sign-in in `<profile>/auth.json`, read without running `grok` or the token.
/// `profile` is Grok's folder: `GROK_HOME`, else `~/.grok`.
/// A saved browser (OIDC) sign-in with a refresh token is [`Login::Plan`]. A missing or unreadable file is `None`:
/// Nexus cannot call that signed out, because Grok may keep its sign-in elsewhere.
pub fn grok_login(profile: &Path) -> Option<Login> {
    let text = std::fs::read_to_string(profile.join("auth.json")).ok()?;
    let saved: serde_json::Value = serde_json::from_str(&text).ok()?;
    saved
        .as_object()?
        .values()
        .any(|entry| {
            entry["auth_mode"] == "oidc" && entry["refresh_token"].as_str().is_some_and(|token| !token.is_empty())
        })
        .then_some(Login::Plan)
}

impl LocalAgentT for Grok {
    fn model_catalog<'a>(
        &self,
        _program: &'a Path,
        _env: &'a HashMap<String, String>,
        _dir: &'a Path,
    ) -> CatalogFuture<'a> {
        Box::pin(async { None })
    }

    /// The profile cache omits hidden models and can lag the models Grok accepts.
    fn models_are_complete(&self, _version: Option<&str>) -> bool {
        false
    }

    fn models<'a>(
        &self,
        _program: &'a Path,
        _path: &'a str,
        _version: Option<&'a str>,
        env: Option<&'a HashMap<String, String>>,
    ) -> ModelFuture<'a> {
        Box::pin(crate::grok_models::discover(env))
    }

    /// [`Login::Plan`] when `grok login` saved a sign-in under `home`. Grok has no status command.
    /// Callers that know the environment use [`crate::settled_login_in`], which honors `GROK_HOME`.
    fn settled_login(&self, home: Option<&str>) -> Option<Login> {
        let home = home.filter(|home| !home.is_empty())?;
        grok_login(&crate::shell::profile_under(Agent::Grok, Path::new(home)))
    }

    fn read_status(&self, _stdout: &str, _stderr: &str) -> (Login, Option<String>) {
        (Login::Unknown, None)
    }

    fn read_account(&self, _stdout: &str) -> Option<String> {
        None
    }

    fn launch(&self, mut options: LaunchOptions) -> (Vec<String>, HashMap<String, String>) {
        crate::grok::subscription_env(&mut options.env);
        (options.args, options.env)
    }

    fn launch_with_credential(
        &self,
        options: LaunchOptions,
        _credential: Credential,
    ) -> (Vec<String>, HashMap<String, String>) {
        self.launch(options)
    }

    fn credential_env<'c>(&self, credential: &'c Credential) -> Result<CredentialEnv<'c>, ProviderError> {
        match credential {
            Credential::AgentLogin { account_dir: None, .. } => Ok(CredentialEnv {
                set: vec![("GROK_DISABLE_API_KEY_AUTH", "true".into())],
                remove: Agent::Grok.entry().billing.plan_overrides.to_vec(),
                args: Vec::new(),
            }),
            other => Err(ProviderError::NotOffered {
                agent: Agent::Grok,
                kind: other.kind(),
            }),
        }
    }

    fn shell_variable(&self, _name: &str, _value: &str) -> Option<[String; 2]> {
        None
    }

    fn takes_short_model_flags(&self) -> bool {
        true
    }

    fn provider_model_id(&self, id: &str) -> String {
        id.to_string()
    }

    fn takes_instructions(&self) -> bool {
        false
    }

    fn with_instructions(&self, args: &[String], _text: &str) -> Vec<String> {
        args.to_vec()
    }

    fn takes_recording(&self) -> bool {
        false
    }

    fn takes_prompt_argument(&self) -> bool {
        true
    }

    fn with_recording(&self, args: &[String], _prompt: &str, _sheet: &Path) -> Vec<String> {
        args.to_vec()
    }

    fn memory(&self, _home: &Path, _repo: &Path) -> std::io::Result<Vec<nexus_agent_memory::NativeEntry>> {
        crate::native_memory::unsupported()
    }

    fn write_memory(&self, _home: &Path, _repo: &Path, _entries: &[nexus_agent_memory::Entry]) -> std::io::Result<()> {
        crate::native_memory::unsupported()
    }

    /// Grok writes each session's updates to `<profile>/sessions/<folder>/<id>/updates.jsonl` ([`grok_sessions`]).
    fn keeps_transcript(&self) -> bool {
        true
    }

    /// The one session in this folder whose updates changed since `since`. None when none or more than one did: a
    /// wrong id would sync someone else's session.
    fn newest_conversation(&self, home: &Path, cwd: &Path, since: SystemTime) -> Option<String> {
        let since = since.checked_sub(super::FILE_CLOCK_SLACK).unwrap_or(since);
        let mut ids = std::fs::read_dir(grok_sessions(home, cwd))
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let id = entry.file_name().into_string().ok().filter(|id| is_uuid(id))?;
                let modified = std::fs::metadata(entry.path().join(UPDATES)).ok()?.modified().ok()?;
                (modified >= since).then_some(id)
            });
        let id = ids.next()?;
        ids.next().is_none().then_some(id)
    }

    fn transcript(&self, home: &Path, cwd: &Path, id: &str) -> Option<PathBuf> {
        let path = grok_sessions(home, cwd).join(id).join(UPDATES);
        (is_uuid(id) && path.is_file()).then_some(path)
    }
}

/// The file in a Grok session's folder that holds its updates, one JSON-RPC notification a line.
const UPDATES: &str = "updates.jsonl";

/// The folder where Grok keeps the sessions of `cwd`: `<profile>/sessions/` and the folder's canonical path,
/// percent-encoded except for the unreserved characters of RFC 3986.
fn grok_sessions(profile: &Path, cwd: &Path) -> PathBuf {
    let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut name = String::new();
    for byte in cwd.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            name.push(byte as char);
        } else {
            name.push_str(&format!("%{byte:02X}"));
        }
    }
    profile.join("sessions").join(name)
}

/// A UUID in its hyphenated form only, as Grok names its sessions.
fn is_uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNED_IN: &str = r#"{"https://auth.x.ai::a":{"auth_mode":"oidc","refresh_token":"r","key":"k"}}"#;

    /// A folder that goes away with the test, even when an assertion fails.
    struct Folder(PathBuf);

    impl Folder {
        fn new(auth: Option<&str>) -> Self {
            let dir = std::env::temp_dir().join(format!("nexus-grok-login-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(dir.join(".grok")).expect("create the test Grok folder");
            if let Some(auth) = auth {
                std::fs::write(dir.join(".grok/auth.json"), auth).expect("write the test auth file");
            }
            Self(dir)
        }

        fn profile(&self) -> PathBuf {
            self.0.join(".grok")
        }

        fn home(&self) -> &str {
            self.0.to_str().expect("a UTF-8 temporary folder")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_saved_browser_sign_in_is_the_plan() {
        let folder = Folder::new(Some(SIGNED_IN));
        assert_eq!(grok_login(&folder.profile()), Some(Login::Plan));
        assert_eq!(
            crate::settled_login(Agent::Grok, Some(folder.home())),
            Some(Login::Plan)
        );
    }

    #[test]
    fn no_file_an_unreadable_file_or_no_usable_sign_in_stays_unchecked() {
        for auth in [
            None,
            Some("not json"),
            Some("{}"),
            Some("[]"),
            Some(r#"{"x":"not an object"}"#),
            Some(r#"{"x":[1,2]}"#),
            Some(r#"{"x":{"auth_mode":"oidc"}}"#),
            Some(r#"{"x":{"auth_mode":"oidc","refresh_token":5}}"#),
            Some(r#"{"x":{"auth_mode":"oidc","refresh_token":""}}"#),
            Some(r#"{"x":{"auth_mode":"key","refresh_token":"r"}}"#),
        ] {
            let folder = Folder::new(auth);
            assert_eq!(grok_login(&folder.profile()), None, "{auth:?}");
        }
        assert_eq!(crate::settled_login(Agent::Grok, None), None);
        assert_eq!(crate::settled_login(Agent::Grok, Some("")), None);
    }

    #[test]
    fn a_session_is_found_under_its_encoded_folder_once_it_writes_updates() -> std::io::Result<()> {
        use crate::agents::{FILE_CLOCK_SLACK, local};
        let folder = Folder::new(None);
        let profile = folder.profile();
        let cwd = folder.0.join("my repo-1");
        std::fs::create_dir_all(&cwd)?;
        let grok = local(Agent::Grok);
        let canonical = std::fs::canonicalize(&cwd)?.display().to_string();
        let encoded = canonical.replace('/', "%2F").replace(' ', "%20");
        let sessions = profile.join("sessions").join(encoded);
        let write = |id: &str| {
            std::fs::create_dir_all(sessions.join(id))?;
            std::fs::write(sessions.join(id).join(UPDATES), b"{}\n")
        };
        let older = "11111111-1111-4111-8111-111111111111";
        write(older)?;
        std::thread::sleep(FILE_CLOCK_SLACK * 2);
        let since = SystemTime::now();
        assert_eq!(grok.newest_conversation(&profile, &cwd, since), None);
        let id = "0b9c8a1e-6f4d-4b2a-9c3e-1d2f3a4b5c6d";
        // A session folder with no updates yet, and a folder that is not a session, do not count.
        std::fs::create_dir_all(sessions.join(id))?;
        std::fs::create_dir_all(sessions.join("notes"))?;
        std::fs::write(sessions.join("notes").join(UPDATES), b"{}\n")?;
        assert_eq!(grok.newest_conversation(&profile, &cwd, since), None);
        assert_eq!(grok.transcript(&profile, &cwd, id), None);
        write(id)?;
        assert_eq!(grok.newest_conversation(&profile, &cwd, since).as_deref(), Some(id));
        assert_eq!(
            grok.transcript(&profile, &cwd, id),
            Some(sessions.join(id).join(UPDATES))
        );
        assert_eq!(grok.transcript(&profile, &cwd, "notes"), None);
        // Another Grok in this folder writes meanwhile: the two cannot be told apart.
        write(older)?;
        assert_eq!(grok.newest_conversation(&profile, &cwd, since), None);
        Ok(())
    }

    #[test]
    fn grok_home_decides_which_folder_is_read() {
        let default = Folder::new(Some(SIGNED_IN));
        let moved = Folder::new(None);
        let moved_signed_in = Folder::new(Some(SIGNED_IN));
        let env =
            |grok_home: Option<String>| move |name: &str| (name == "GROK_HOME").then(|| grok_home.clone()).flatten();
        let read =
            |grok_home: Option<String>| crate::settled_login_in(Agent::Grok, Some(default.home()), &env(grok_home));
        // Unset or empty: `~/.grok` under the home folder.
        assert_eq!(read(None), Some(Login::Plan));
        assert_eq!(read(Some(String::new())), Some(Login::Plan));
        // Set: a stale sign-in under `~/.grok` does not count.
        assert_eq!(read(Some(moved.profile().display().to_string())), None);
        assert_eq!(
            read(Some(moved_signed_in.profile().display().to_string())),
            Some(Login::Plan)
        );
    }
}
