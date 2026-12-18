//! A cloud session's `git push`, with the person's own GitHub account. At boot, when `cloud.json` has a push grant
//! ([`crate::cloud::PushFile`]), the host points git's global helper for github.com at itself and sets the author.
//! Then git asks `nexus-host git-credential get` for a token, which speaks git's credential protocol
//! (https://git-scm.com/docs/git-credential, "INPUT/OUTPUT FORMAT") on standard input and output.
//!
//! The helper asks Gateway for one repository, with the machine's own Nexus token and the grant:
//!
//! `POST /v1/cloud/machines/{machineId}/git-credential` with `{ "grant", "repo" }`, answered
//! `{ "repo", "username", "password" }`.
//!
//! The grant is sealed for this machine, so it is no credential by itself. The token stays in memory, goes to git on
//! standard output after the host learns it for history redaction, and stays out of files, logs and errors. A refusal
//! prints nothing to git and one line on standard error for the person.
//!
//! The agents' `gh` gets the same person's token in `GH_TOKEN`, held in memory ([`keep_token`]). Gateway answers it
//! only while the session is open: when Gateway refuses, the host forgets it, so an agent started later gets none.
//! Agents also get `GIT_TERMINAL_PROMPT=0` and `GH_PROMPT_DISABLED=1`, so a refused push fails at once instead of
//! waiting on a terminal prompt.

use std::collections::HashMap;
use std::io::{BufRead as _, Write as _};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use nexus_client::Client;
use serde_json::{Value, json};

use crate::cloud::{CloudFile, SetupFile};
use crate::files::{Credentials, Paths};

#[cfg(unix)]
mod credentials_socket;
#[cfg(unix)]
mod gh;
#[cfg(not(unix))]
mod unsupported;
pub(crate) use credentials_socket::CredentialRecorder;
pub use gh::install as install_gh;
#[cfg(not(unix))]
use unsupported as credentials_socket;
#[cfg(not(unix))]
use unsupported as gh;

/// The user name a GitHub token pushes as.
pub const USERNAME: &str = "x-access-token";
/// Git's name for GitHub.
pub const HOST: &str = "github.com";
/// The commit author when GitHub names none.
pub const DEFAULT_NAME: &str = "Nexus";
pub const DEFAULT_EMAIL: &str = "cloud-session@users.noreply.github.com";
/// The variable an agent's `gh` reads its token from.
pub const TOKEN_KEY: &str = "GH_TOKEN";
/// A variable that already names a GitHub token: the person's own, and then the session's is not added.
pub const OTHER_TOKEN_KEY: &str = "GITHUB_TOKEN";
/// Enables on-demand GitHub CLI credentials after cloud provisioning.
pub const GH_MARKER: &str = "gh-credential";
/// Requests wrapper installation when SSH provisioning runs before the host binary is available.
pub(crate) const GH_PENDING: &str = "gh-credential-pending";
/// Where GitHub answers the person's own profile for a token.
const USER_URL: &str = "https://api.github.com/user";
/// How long that answer may take.
const USER_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the host asks Gateway again for the agents' token.
const REFRESH: Duration = Duration::from_secs(30 * 60);
/// How long a failed ask waits before it tries again.
const RETRY: Duration = Duration::from_secs(30);
/// How long one ask to Gateway may take: git waits on it.
const ASK_TIMEOUT: Duration = Duration::from_secs(15);
/// How many times the host asks for the person's author, and how long it waits between asks. The machine boots
/// before Gateway records its session, so the first asks may be refused.
const AUTHOR_TRIES: u32 = 20;
const AUTHOR_WAIT: Duration = Duration::from_secs(15);

/// The session's GitHub token, for each agent's `gh` ([`add_agent_token`]). In memory only, never on disk.
static AGENT_TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// What git asks a credential helper for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub protocol: Option<String>,
    pub host: Option<String>,
    pub path: Option<String>,
}

impl Request {
    /// The request's `key=value` lines, up to the first blank line or the end of the text. Other keys are ignored.
    pub fn parse(text: &str) -> Request {
        let mut request = Request::default();
        for line in text.lines() {
            if line.trim().is_empty() {
                break;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = Some(value.trim().to_string());
            match key {
                "protocol" => request.protocol = value,
                "host" => request.host = value,
                "path" => request.path = value,
                _ => {}
            }
        }
        request
    }

    /// The repository git asks about: `owner/name` for an HTTPS remote on GitHub. None for any other remote, which
    /// this helper says nothing about.
    pub fn repo(&self) -> Option<String> {
        let https = self
            .protocol
            .as_deref()
            .is_some_and(|it| it.eq_ignore_ascii_case("https"));
        let github = self.host.as_deref().is_some_and(|it| it.eq_ignore_ascii_case(HOST));
        if !https || !github {
            return None;
        }
        repo_of(self.path.as_deref()?)
    }
}

/// `owner/name` from a remote's path, with `.git` dropped. None for anything else.
pub fn repo_of(path: &str) -> Option<String> {
    let repo = path.strip_suffix(".git").unwrap_or(path);
    crate::cloud::valid_repo(repo).then(|| repo.to_string())
}

/// Whether git can be given `token`: empty, or with a space or a control character, it would break the answer.
pub fn usable(token: &str) -> bool {
    !token.is_empty() && !token.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Git's answer: the user name and the token. None for a token git cannot take.
pub fn output(token: &str) -> Option<String> {
    usable(token).then(|| format!("username={USERNAME}\npassword={token}\n"))
}

/// What git's global config gets: this binary as github.com's helper, and the path in the request, so the helper
/// knows which repository git asks about.
pub fn config_pairs(exe: &Path) -> [(&'static str, String); 2] {
    [
        (
            "credential.https://github.com.helper",
            format!("!{} git-credential", shell_word(exe)),
        ),
        ("credential.https://github.com.useHttpPath", "true".to_string()),
    ]
}

/// `path` as one word for git's `!` shell form, which runs through `sh`.
fn shell_word(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// The git author from GitHub's `/user` answer: `name`, else `login`, and the commit email GitHub gives the token's
/// person. The default when the answer has no `id` or `login`.
pub fn author(user: &Value) -> (String, String) {
    let text = |key: &str| {
        user.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let login = text("login");
    let name = text("name").or(login).unwrap_or(DEFAULT_NAME).to_string();
    let email = match (user.get("id").and_then(Value::as_u64), login) {
        (Some(id), Some(login)) => format!("{id}+{login}@users.noreply.github.com"),
        _ => DEFAULT_EMAIL.to_string(),
    };
    (name, email)
}

/// What git's `erase` says for `repo`: git calls it when GitHub answered 401 (the token is not valid, or it expired).
/// A 403 (the token is valid but may not push) shows GitHub's own message instead: git calls no helper then. The text
/// holds no token.
pub fn refused(repo: &str) -> String {
    format!(
        "GitHub did not accept your GitHub token for {repo}. Connect your GitHub account in Nexus again, or start the session from the desktop app."
    )
}

/// Why Gateway gave no token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskError {
    /// Gateway refused it (4xx): the grant, the repository, the session or the connection. Its words, no token.
    Refused(String),
    /// Anything else: Gateway did not answer, or answered badly. Asking again may work.
    Failed(String),
}

impl AskError {
    pub fn message(&self) -> &str {
        match self {
            AskError::Refused(message) | AskError::Failed(message) => message,
        }
    }
}

fn ask_error(error: nexus_client::Error) -> AskError {
    match error {
        nexus_client::Error::Core(core) if (400..500).contains(&core.status) => AskError::Refused(core.message.clone()),
        error => AskError::Failed(error.to_string()),
    }
}

/// One ask to Gateway: this machine's own client, its id, and the push grant.
struct Ask {
    client: Client,
    machine_id: String,
    grant: String,
}

impl Ask {
    /// None when this machine has no `cloud.json`, no push grant or no Nexus key: then git is left as it is.
    fn load(paths: &Paths) -> Option<Ask> {
        let file = CloudFile::load(&paths.cloud())?;
        let grant = file.push.as_ref()?.grant.clone();
        let credentials = Credentials::load(&paths.credentials())?;
        let gateway = file
            .gateway_url
            .clone()
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| credentials.gateway.clone());
        let mut options = crate::gateway::client_options(&gateway, Some(credentials.token));
        // git waits on the ask: a short limit and no retry, so a wedged Gateway fails the push in seconds.
        options.timeout = ASK_TIMEOUT;
        options.retry = false;
        Some(Ask {
            client: Client::new(options),
            machine_id: file.machine_id,
            grant,
        })
    }

    /// The token for one repository. Its error is Gateway's own words, which never hold a token.
    async fn token(&self, repo: &str) -> Result<String, AskError> {
        // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/git-credential`).
        let answer = self
            .client
            .post(
                &format!("/v1/cloud/machines/{}/git-credential", self.machine_id),
                json!({ "grant": self.grant, "repo": repo }),
            )
            .await
            .map_err(ask_error)?;
        answer
            .get("password")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|token| usable(token))
            .map(str::to_string)
            .ok_or_else(|| AskError::Failed("Gateway gave no token for the repository".to_string()))
    }

    /// The author of `repo`'s person: a token for it, then GitHub's answer for the token.
    async fn author(&self, repo: &str) -> Result<(String, String), String> {
        let token = self.token(repo).await.map_err(|error| error.message().to_string())?;
        let user = self.user(&token).await?;
        Ok(author(&user))
    }

    /// GitHub's answer for `token`: `GET https://api.github.com/user`.
    async fn user(&self, token: &str) -> Result<Value, String> {
        let answer = self
            .client
            .http()
            .get(USER_URL)
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "application/vnd.github+json")
            .timeout(USER_TIMEOUT)
            .send()
            .await
            .map_err(|error| format!("GitHub did not answer: {error}"))?;
        let status = answer.status();
        if !status.is_success() {
            return Err(format!("GitHub answered {status} for the token"));
        }
        answer
            .json::<Value>()
            .await
            .map_err(|error| format!("GitHub's answer is not JSON: {error}"))
    }
}

/// The session's primary repository, from `cloud.json`'s setup: the one its push grant was made for.
fn primary(file: &CloudFile) -> Option<String> {
    file.setup
        .as_ref()
        .and_then(SetupFile::repositories)
        .and_then(|repos| repos.into_iter().next())
        .map(|entry| entry.repo)
}

/// Adds this session's GitHub token to an agent's environment, unless `env` already names one ([`with_gh_token`]),
/// and turns git's and `gh`'s terminal prompts off ([`no_prompts`]). True when it added a token.
pub fn add_agent_token(env: &mut HashMap<String, String>) -> bool {
    no_prompts(env);
    let token = AGENT_TOKEN.lock().ok().and_then(|held| held.clone());
    with_gh_token(env, token.as_deref())
}

/// An agent has no terminal to answer: git and `gh` fail at once instead of asking for a user name. A value the
/// environment already sets stays.
pub fn no_prompts(env: &mut HashMap<String, String>) {
    for (key, value) in [("GIT_TERMINAL_PROMPT", "0"), ("GH_PROMPT_DISABLED", "1")] {
        env.entry(key.to_string()).or_insert_with(|| value.to_string());
    }
}

/// Sets what the agents' `gh` gets: the new token, or none.
fn hold(token: Option<String>) {
    if let Ok(mut held) = AGENT_TOKEN.lock() {
        *held = token;
    }
}

/// What one ask did to the held token, and how long to wait before the next.
fn after(answer: &Result<String, AskError>) -> (Option<Option<String>>, Duration) {
    match answer {
        Ok(token) => (Some(Some(token.clone())), REFRESH),
        // Gateway refused: the session ended, or the person may no longer push. Forget the token.
        Err(AskError::Refused(_)) => (Some(None), RETRY),
        // Gateway did not answer: the last good token stays, and Gateway is asked again soon.
        Err(AskError::Failed(_)) => (None, RETRY),
    }
}

/// `env` with [`TOKEN_KEY`] set to `token`, unless it already holds a GitHub token of its own: the person's own
/// `GH_TOKEN` or `GITHUB_TOKEN` stays. True when it set one.
pub fn with_gh_token(env: &mut HashMap<String, String>, token: Option<&str>) -> bool {
    let named = |key: &str| env.get(key).is_some_and(|value| !value.trim().is_empty());
    let Some(token) = token.filter(|token| usable(token)) else {
        return false;
    };
    if named(TOKEN_KEY) || named(OTHER_TOKEN_KEY) {
        return false;
    }
    env.insert(TOKEN_KEY.to_string(), token.to_string());
    true
}

/// Keeps the agents' token while `cloud.json` has a push grant: the primary repository's token, asked again every 30
/// minutes. Gateway's refusal (the session ended) forgets it. When Gateway does not answer, the last good token stays
/// and Gateway is asked again after [`RETRY`]. A refusal is printed once, not at each ask.
pub(crate) async fn keep_token(paths: Paths, secrets: crate::secrets::HistorySecrets) {
    let mut last_error: Option<String> = None;
    loop {
        let (ask, repo) = match (
            Ask::load(&paths),
            CloudFile::load(&paths.cloud()).as_ref().and_then(primary),
        ) {
            (Some(ask), Some(repo)) => (ask, repo),
            _ => {
                // Not a cloud machine with a push grant (yet, or any more): look again.
                tokio::time::sleep(crate::cloud::SETUP_LOOK).await;
                continue;
            }
        };
        secrets.remember([ask.grant.as_str()]);
        let answer = ask.token(&repo).await;
        let said = answer.as_ref().err().map(|error| error.message().to_string());
        if said.is_some() && said != last_error {
            eprintln!(
                "nexus-host: no GitHub token for the agents: {}",
                said.as_deref().unwrap_or_default()
            );
        }
        last_error = said;
        let (held, wait) = after(&answer);
        if let Some(token) = held {
            secrets.remember(token.as_deref());
            hold(token);
        }
        tokio::time::sleep(wait).await;
    }
}

/// Points git at this helper and sets the author, once `cloud.json` is there with a push grant. Best effort: a
/// failure is one line on standard error, and the machine's setup goes on. A person's own `user.name` and
/// `user.email` are kept.
///
/// The author. An unset name or email gets the default at once, so a commit never waits or asks. Then the host asks
/// for the person's GitHub identity, up to [`AUTHOR_TRIES`] times: the machine boots before Gateway records its
/// session, so the first asks may be refused. The person's identity replaces only a value that is still the default.
pub async fn begin(paths: Paths) {
    let file = loop {
        if let Some(file) = CloudFile::load(&paths.cloud()) {
            break file;
        }
        tokio::time::sleep(crate::cloud::SETUP_LOOK).await;
    };
    if file.push.is_none() {
        return;
    }
    if paths.dir.join(GH_PENDING).is_file() {
        let home = nexus_client::config::home_dir(&|name| std::env::var(name).ok());
        if let Err(error) = install_gh(&paths, &home) {
            eprintln!("nexus-host: could not install the GitHub CLI wrapper: {error}");
        }
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            eprintln!("nexus-host: no git credential helper without the path of this binary: {error}");
            return;
        }
    };
    let pairs = config_pairs(&exe);
    let unset = tokio::task::spawn_blocking(move || {
        for (key, value) in pairs {
            if !set(key, &value) {
                eprintln!("nexus-host: could not set git's {key}");
            }
        }
        let unset = (git_value("user.name").is_none(), git_value("user.email").is_none());
        set_author(unset, (DEFAULT_NAME, DEFAULT_EMAIL));
        unset
    })
    .await
    .unwrap_or((false, false));
    if unset == (false, false) {
        return;
    }
    let Some(repo) = primary(&file) else {
        eprintln!("nexus-host: git keeps the default author: cloud.json names no repository");
        return;
    };
    let mut last = String::new();
    for _ in 0..AUTHOR_TRIES {
        let person = match Ask::load(&paths) {
            Some(ask) => ask.author(&repo).await,
            None => Err("the push grant is gone".to_string()),
        };
        match person {
            Ok((name, email)) => {
                let _ = tokio::task::spawn_blocking(move || {
                    let now = (git_value("user.name"), git_value("user.email"));
                    set_author(still_default(unset, &now), (&name, &email));
                })
                .await;
                return;
            }
            Err(error) => last = error,
        }
        tokio::time::sleep(AUTHOR_WAIT).await;
    }
    eprintln!("nexus-host: git keeps the default author: {last}");
}

/// Which of the author's values the host set to the default (`unset`) and are still the default (`now`): only those
/// get the person's identity. A value someone set meanwhile stays.
fn still_default(unset: (bool, bool), now: &(Option<String>, Option<String>)) -> (bool, bool) {
    (
        unset.0 && now.0.as_deref() == Some(DEFAULT_NAME),
        unset.1 && now.1.as_deref() == Some(DEFAULT_EMAIL),
    )
}

/// Sets git's global `user.name` and `user.email` where `which` says so.
fn set_author(which: (bool, bool), (name, email): (&str, &str)) {
    if which.0 && !set("user.name", name) {
        eprintln!("nexus-host: could not set git's user.name");
    }
    if which.1 && !set("user.email", email) {
        eprintln!("nexus-host: could not set git's user.email");
    }
}

/// `nexus-host git-credential <get|store|erase>`: git's credential protocol on standard input and output. `get`
/// answers Gateway's token for the repository git names, or nothing when it cannot. `store` does nothing. `erase`
/// tells the person why their token was refused, since GitHub's own answer names no cause.
pub async fn credential(paths: &Paths, action: &str) -> Result<(), String> {
    let request = Request::parse(&read_request());
    match action {
        "store" => Ok(()),
        "erase" => {
            // git calls this after GitHub refused the credential. One line, and no token in it.
            if let Some(repo) = request.repo() {
                eprintln!("nexus-host: {}", refused(&repo));
            }
            Ok(())
        }
        "get" => {
            let Some(repo) = request.repo() else {
                return Ok(());
            };
            match credential_reply(paths, &repo).await {
                Err(error) => eprintln!("nexus-host: {error}"),
                Ok(Some(answer)) => {
                    print!("{answer}");
                    let _ = std::io::stdout().flush();
                }
                Ok(None) => {}
            }
            Ok(())
        }
        _ => Err("Usage: nexus-host git-credential <get|store|erase>".to_string()),
    }
}

/// The same registered credential used by Git, for GitHub CLI calls without a repository argument.
pub async fn gh_token(paths: &Paths) -> Result<Option<String>, String> {
    if !paths.dir.join(GH_MARKER).is_file() {
        return Ok(None);
    }
    let Some(repo) = CloudFile::load(&paths.cloud()).as_ref().and_then(primary) else {
        return Ok(None);
    };
    registered_token(paths, &repo).await
}

async fn credential_reply(paths: &Paths, repo: &str) -> Result<Option<String>, String> {
    Ok(registered_token(paths, repo).await?.as_deref().and_then(output))
}

async fn registered_token(paths: &Paths, repo: &str) -> Result<Option<String>, String> {
    let Some(ask) = Ask::load(paths) else { return Ok(None) };
    let token = ask.token(repo).await.map_err(|error| error.message().to_string())?;
    credentials_socket::record(paths, &token)
        .await
        .map_err(|_| "Could not register the GitHub credential with the running host.".to_string())?;
    Ok(Some(token))
}

/// The request on standard input, up to its first blank line or its end.
fn read_request() -> String {
    let mut text = String::new();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            break;
        }
        text.push_str(&line);
        text.push('\n');
    }
    text
}

/// `git config --global <key> <value>`. True when it succeeded.
fn set(key: &str, value: &str) -> bool {
    nexus_workbench::process::command("git")
        .args(["config", "--global", key, value])
        .output()
        .is_ok_and(|out| out.status.success())
}

/// What git's global config says for `key`. None when it is not set.
fn git_value(key: &str) -> Option<String> {
    let out = nexus_workbench::process::command("git")
        .args(["config", "--global", "--get", key])
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[test]
    fn reads_gits_request_up_to_the_blank_line() {
        let request = Request::parse("protocol=https\nhost=github.com\n\npath=other/one\n");
        assert_eq!(request.protocol.as_deref(), Some("https"));
        assert_eq!(request.host.as_deref(), Some("github.com"));
        assert_eq!(request.path, None);
        // No blank line, an unknown key, and a line with no `=`: all read as far as the text goes.
        let request = Request::parse("protocol=https\nhost=github.com\nwwwauth[]=Basic realm=x\npath=acme/web.git");
        assert_eq!(request.path.as_deref(), Some("acme/web.git"));
        assert_eq!(Request::parse(""), Request::default());
    }

    #[test]
    fn only_a_github_https_remote_names_a_repository() {
        let request = Request::parse("protocol=https\nhost=github.com\npath=acme/web.git");
        assert_eq!(request.repo().as_deref(), Some("acme/web"));
        let named = |text: &str| Request::parse(text).repo();
        assert_eq!(
            named("protocol=https\nhost=GitHub.com\npath=Acme-Inc/web.app_2"),
            Some("Acme-Inc/web.app_2".to_string())
        );
        for other in [
            "protocol=http\nhost=github.com\npath=acme/web.git",
            "protocol=https\nhost=gitlab.com\npath=acme/web.git",
            "protocol=https\nhost=github.com\npath=acme",
            "protocol=https\nhost=github.com\npath=acme/web/x",
            "protocol=https\nhost=github.com\npath=../web",
            "host=github.com\npath=acme/web",
            "protocol=https\npath=acme/web",
        ] {
            assert_eq!(named(other), None, "{other}");
        }
    }

    #[test]
    fn the_answer_is_the_user_name_and_the_token() {
        assert_eq!(
            output("ghs_123").as_deref(),
            Some("username=x-access-token\npassword=ghs_123\n")
        );
        // A token git cannot take whole is never printed.
        for bad in ["", "two words", "line\nbreak", "null\0byte"] {
            assert_eq!(output(bad), None, "{bad}");
        }
    }

    /// Unix only: it runs `/bin/sh`.
    #[cfg(unix)]
    #[test]
    fn the_helper_is_this_binary_quoted_for_the_shell() {
        let pairs = config_pairs(&PathBuf::from("/usr/local/bin/nexus-host"));
        assert_eq!(
            pairs,
            [
                (
                    "credential.https://github.com.helper",
                    "!'/usr/local/bin/nexus-host' git-credential".to_string()
                ),
                ("credential.https://github.com.useHttpPath", "true".to_string()),
            ]
        );
        // A space and a quote stay one word for `sh`.
        let spaced = config_pairs(&PathBuf::from("/home/ada/my bin/nexus-host"));
        assert_eq!(spaced[0].1, "!'/home/ada/my bin/nexus-host' git-credential");
        let quoted = config_pairs(&PathBuf::from("/home/o'brien/nexus-host"));
        assert_eq!(quoted[0].1, r"!'/home/o'\''brien/nexus-host' git-credential");
        // `sh` reads each of them back as the path.
        for path in ["/home/ada/my bin/nexus-host", "/home/o'brien/nexus-host"] {
            let word = shell_word(Path::new(path));
            let echoed = nexus_workbench::process::command("/bin/sh")
                .args(["-c", &format!("printf %s {word}")])
                .output()
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(String::from_utf8_lossy(&echoed.stdout), path);
        }
    }

    #[test]
    fn the_author_is_the_persons_name_and_commit_email() {
        let full = json!({ "id": 4242, "login": "ada", "name": "Ada Lovelace" });
        assert_eq!(
            author(&full),
            (
                "Ada Lovelace".to_string(),
                "4242+ada@users.noreply.github.com".to_string()
            )
        );
        // No name: the login. A blank name is no name.
        assert_eq!(
            author(&json!({ "id": 7, "login": "ada", "name": "  " })),
            ("ada".to_string(), "7+ada@users.noreply.github.com".to_string())
        );
        // No id: the login still names the author, and the email is the default.
        assert_eq!(
            author(&json!({ "login": "ada" })),
            ("ada".to_string(), DEFAULT_EMAIL.to_string())
        );
        // No login, an empty one, or nothing at all: the default.
        for thin in [
            json!({ "id": 7 }),
            json!({ "id": 7, "login": "" }),
            json!({}),
            Value::Null,
        ] {
            assert_eq!(
                author(&thin),
                (DEFAULT_NAME.to_string(), DEFAULT_EMAIL.to_string()),
                "{thin}"
            );
        }
    }

    #[test]
    fn a_cloud_files_push_grant_is_never_printed() {
        let file: CloudFile = serde_json::from_str(r#"{"machineId":"m1","push":{"grant":"sealed-push"}}"#)
            .unwrap_or_else(|e| panic!("{e}"));
        let push = file.push.as_ref().unwrap_or_else(|| panic!("no push"));
        assert_eq!(push.grant, "sealed-push");
        assert!(!format!("{push:?}").contains("sealed-push"));
        assert!(!format!("{file:?}").contains("sealed-push"));
    }

    #[test]
    fn the_agents_token_never_overrides_the_persons_own() {
        let added = |env: &[(&str, &str)], token: Option<&str>| {
            let mut env: HashMap<String, String> = env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            let set = with_gh_token(&mut env, token);
            (set, env.get(TOKEN_KEY).cloned())
        };
        assert_eq!(added(&[], Some("ghp_session")), (true, Some("ghp_session".into())));
        // The person's own token stays, whichever variable names it, and no second one is added.
        assert_eq!(
            added(&[(TOKEN_KEY, "ghp_mine")], Some("ghp_session")),
            (false, Some("ghp_mine".into()))
        );
        assert_eq!(
            added(&[(OTHER_TOKEN_KEY, "ghp_mine")], Some("ghp_session")),
            (false, None)
        );
        // An empty one names no token.
        assert_eq!(
            added(&[(TOKEN_KEY, "  ")], Some("ghp_session")),
            (true, Some("ghp_session".into()))
        );
        // Nothing held, or a token git could not take: nothing added.
        assert_eq!(added(&[], None), (false, None));
        assert_eq!(added(&[], Some("two words")), (false, None));
    }

    #[test]
    fn the_erased_credential_says_why_in_the_persons_words() {
        let said = refused("acme/web");
        assert!(
            said.starts_with("GitHub did not accept your GitHub token for acme/web."),
            "{said}"
        );
        assert!(said.ends_with("or start the session from the desktop app."), "{said}");
    }

    /// A Gateway that answers one fixed `(status, body)` and records each request's first line, headers and body.
    async fn gateway(status: u16, body: &'static str) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buffer = vec![0u8; 16 * 1024];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(text);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        (url, seen)
    }

    /// A host folder with `cloud.json` (pointing at `url`, with a push grant) and the machine's Nexus key.
    fn machine(url: &str, name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!("nh-push-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let cloud = json!({ "machineId": "cm_1", "gatewayUrl": url, "push": { "grant": "sealed-push" } });
        std::fs::write(dir.join("cloud.json"), cloud.to_string()).unwrap_or_else(|e| panic!("{e}"));
        let credentials = json!({ "gateway": url, "token": "nx_machine", "label": "Cloud machine cm_1" });
        let paths = Paths::at(dir);
        std::fs::write(paths.credentials(), credentials.to_string()).unwrap_or_else(|e| panic!("{e}"));
        paths
    }

    #[tokio::test]
    async fn the_helper_asks_gateway_for_one_repository_with_the_machines_token_and_grant() {
        let (url, seen) = gateway(
            200,
            r#"{"repo":"acme/web","username":"x-access-token","password":"ghp_person"}"#,
        )
        .await;
        let paths = machine(&url, "ok");
        let ask = Ask::load(&paths).unwrap_or_else(|| panic!("a push grant"));
        assert_eq!(ask.token("acme/web").await, Ok("ghp_person".to_string()));
        let request = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[0].clone();
        assert!(
            request.starts_with("POST /v1/cloud/machines/cm_1/git-credential "),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer nx_machine"),
            "{request}"
        );
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap_or_default())
            .unwrap_or_else(|e| panic!("{e}: {request}"));
        assert_eq!(body, json!({ "grant": "sealed-push", "repo": "acme/web" }));
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    /// Unix only: the host learns the token over its Unix socket.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_helper_waits_for_the_host_to_learn_the_requested_repository_token() {
        let (url, _) = gateway(200, r#"{"repo":"sample/secondary","password":"fake-secondary-token"}"#).await;
        let paths = machine(&url, "registered");
        paths.create().expect("private run folder");
        let secrets = crate::secrets::HistorySecrets::default();
        let recorder = CredentialRecorder::start(&paths, secrets.clone()).expect("recorder");

        let reply = credential_reply(&paths, "sample/secondary").await.expect("reply");
        assert_eq!(reply, output("fake-secondary-token"));
        assert!(secrets.hides("fake-secondary-token"));

        drop(recorder);
        assert!(credential_reply(&paths, "sample/secondary").await.is_err());
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[tokio::test]
    async fn gateways_refusal_is_its_own_words_and_is_asked_once() {
        let (url, seen) = gateway(
            409,
            r#"{"error":{"type":"invalid_request_error","code":"session_ended","message":"This session ended"}}"#,
        )
        .await;
        let paths = machine(&url, "refused");
        let ask = Ask::load(&paths).unwrap_or_else(|| panic!("a push grant"));
        assert_eq!(
            ask.token("acme/web").await,
            Err(AskError::Refused("This session ended".to_string()))
        );
        assert_eq!(seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len(), 1);
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[tokio::test]
    async fn a_gateway_that_fails_is_not_asked_again_by_the_helper() {
        let (url, seen) = gateway(503, r#"{"error":{"type":"api_error","message":"down"}}"#).await;
        let paths = machine(&url, "down");
        let ask = Ask::load(&paths).unwrap_or_else(|| panic!("a push grant"));
        assert!(matches!(ask.token("acme/web").await, Err(AskError::Failed(_))));
        assert_eq!(seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len(), 1);
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn the_persons_author_replaces_only_the_hosts_default() {
        let default = (Some(DEFAULT_NAME.to_string()), Some(DEFAULT_EMAIL.to_string()));
        assert_eq!(still_default((true, true), &default), (true, true));
        // The host set only the email: the name was the person's own, and stays.
        assert_eq!(still_default((false, true), &default), (false, true));
        // Someone set the name meanwhile: it stays.
        let changed = (Some("Ada".to_string()), Some(DEFAULT_EMAIL.to_string()));
        assert_eq!(still_default((true, true), &changed), (false, true));
        assert_eq!(still_default((true, true), &(None, None)), (false, false));
    }

    #[test]
    fn a_refusal_forgets_the_agents_token_and_a_failure_keeps_it() {
        assert_eq!(after(&Ok("ghp_new".into())), (Some(Some("ghp_new".into())), REFRESH));
        assert_eq!(after(&Err(AskError::Refused("ended".into()))), (Some(None), RETRY));
        assert_eq!(after(&Err(AskError::Failed("down".into()))), (None, RETRY));
    }

    #[test]
    fn an_agent_never_waits_on_a_prompt() {
        let mut env = HashMap::new();
        no_prompts(&mut env);
        assert_eq!(env.get("GIT_TERMINAL_PROMPT").map(String::as_str), Some("0"));
        assert_eq!(env.get("GH_PROMPT_DISABLED").map(String::as_str), Some("1"));
        let mut own: HashMap<String, String> = [("GIT_TERMINAL_PROMPT".to_string(), "1".to_string())].into();
        no_prompts(&mut own);
        assert_eq!(own.get("GIT_TERMINAL_PROMPT").map(String::as_str), Some("1"));
    }
}
