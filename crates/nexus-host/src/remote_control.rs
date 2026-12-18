//! "Enable Remote control on this computer?" on a server: the desktop app's question, words and rules
//! (`nexus_workbench::device_link::consent`), once per account. `nexus-host pair` asks it on a terminal once the server
//! is a trusted device. `nexus-host remote-control on --yes` is the explicit answer where nobody can be asked, and
//! `nexus-host remote-control off` takes a yes back. Signing in again (`nexus-host login`) signs the last account out
//! of Remote control first, while its token still works, as the desktop app's sign-out does. An organization that keeps end-to-end encrypted
//! sessions is never asked.
//!
//! The answer stays in the host's own store (`workbench.sqlite3`), where its link host reads it. The app's own service
//! (`nexus-host local`) is never asked: the app asks for its computer.

use std::io::{BufRead as _, IsTerminal as _, Write as _};

use nexus_client::Client;
use nexus_workbench::device_link::consent::{ASK, SIGN_IN_AGAIN, TITLE};
use nexus_workbench::device_link::consent_answer::{Answerer, Standing};
use nexus_workbench::session_sync::{GatewayBackend, KeyStore};
use nexus_workbench::store::Store;

use crate::files::{Credentials, Paths};
use crate::gateway::client_options;

/// The file in the host's folder that keeps the last `nexus-host login`, in Unix ms: a yes needs one within 18 hours.
const SIGNED_IN_AT: &str = "last-sign-in";

const USAGE: &str = "Usage: nexus-host remote-control [status | on [--yes] | off]";
const ON: &str = "Remote control is on: Nexus servers hold this server's sessions for your other devices.";
const OFF: &str = "Nexus servers do not hold this server's sessions. `nexus-host remote-control on` asks again.";
const NOT_NOW: &str = "Not answered. `nexus-host remote-control on` asks again.";
const HOW: &str = "Nexus servers hold this server's sessions only after you agree. Run `nexus-host remote-control on --yes` to agree, or run it on a terminal to be asked.";
const END_TO_END: &str =
    "Your organization keeps sessions end-to-end encrypted, so Nexus servers never hold them, and nothing is asked.";
const NOT_TRUSTED: &str = "This server is not a trusted device yet: run `nexus-host login`, then `nexus-host pair`.";

/// When the person last signed this server in, by its clock. None before the first `nexus-host login` that kept it.
pub fn signed_in_at(paths: &Paths) -> Option<i64> {
    std::fs::read_to_string(paths.dir.join(SIGNED_IN_AT))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Keeps `at` as the last sign-in.
pub fn mark_signed_in(paths: &Paths, at: i64) -> crate::Result<()> {
    crate::files::save_private(&paths.dir.join(SIGNED_IN_AT), &format!("{at}\n"))
}

/// What a typed reply means: `y` or `yes` agrees, `n` or `no` declines, anything else leaves the question open.
pub fn reply(line: &str) -> Option<bool> {
    match line.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

/// How this call settles an open question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Ask,
    Yes,
    Tell,
}

fn prompt() -> Option<bool> {
    print!("{TITLE}\n{ASK}\nEnable it? [y/n, Enter: not now] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    reply(&line)
}

/// The server's backend for `credentials`, as its session sync connects it. None when it has no device key.
async fn backend(paths: &Paths, credentials: &Credentials) -> crate::Result<Option<GatewayBackend>> {
    let Some(device) = crate::session_sync::load_key(&paths.device_key())? else {
        return Ok(None);
    };
    let client = Client::new(client_options(&credentials.gateway, Some(credentials.token.clone())));
    let scope = format!(
        "{}|{}",
        credentials.gateway,
        credentials.org.clone().unwrap_or_default()
    );
    let keys = std::sync::Arc::new(KeyStore::open(&paths.session_sync_keys())?);
    GatewayBackend::connect(client, scope, device, keys, true)
        .await
        .map(Some)
}

/// Settles the question for the signed-in account. The line to print.
async fn settle(paths: &Paths, how: How) -> crate::Result<&'static str> {
    let credentials = Credentials::load(&paths.credentials()).ok_or(NOT_TRUSTED)?;
    let backend = backend(paths, &credentials).await?.ok_or(NOT_TRUSTED)?;
    let store = Store::open(&paths.store())?;
    let answerer = Answerer::new(&store, &backend);
    match answerer.standing().await? {
        Standing::EndToEnd => return Ok(END_TO_END),
        Standing::Answered(true) => return Ok(ON),
        Standing::Answered(false) if how != How::Yes => return Ok(OFF),
        Standing::Answered(false) | Standing::Unanswered => {}
    }
    let accept = match how {
        How::Yes => true,
        How::Tell => return Ok(HOW),
        How::Ask => match prompt() {
            Some(accept) => accept,
            None => return Ok(NOT_NOW),
        },
    };
    answerer
        .answer(accept, signed_in_at(paths))
        .await
        .map_err(|error| match error.as_str() {
            SIGN_IN_AGAIN => format!("{SIGN_IN_AGAIN} Run `nexus-host login`."),
            _ => error,
        })?;
    Ok(if accept { ON } else { OFF })
}

/// `nexus-host remote-control [status | on [--yes] | off]`.
pub async fn command(args: &[String]) -> crate::Result<()> {
    let paths = Paths::from_env(&nexus_client::config::home_dir(&|name| std::env::var(name).ok()));
    let yes = args.iter().any(|arg| arg == "--yes");
    let line = match args.get(1).map(String::as_str) {
        None | Some("status") => status(&paths).await?,
        Some("on") => {
            let how = match (yes, std::io::stdin().is_terminal()) {
                (true, _) => How::Yes,
                (false, true) => How::Ask,
                (false, false) => How::Tell,
            };
            settle(&paths, how).await?
        }
        Some("off") => withdraw(&paths).await?,
        Some(_) => return Err(USAGE.into()),
    };
    println!("{line}");
    Ok(())
}

async fn status(paths: &Paths) -> crate::Result<&'static str> {
    let credentials = Credentials::load(&paths.credentials()).ok_or(NOT_TRUSTED)?;
    let backend = backend(paths, &credentials).await?.ok_or(NOT_TRUSTED)?;
    let store = Store::open(&paths.store())?;
    Ok(match Answerer::new(&store, &backend).standing().await? {
        Standing::EndToEnd => END_TO_END,
        Standing::Answered(true) => ON,
        Standing::Answered(false) => OFF,
        Standing::Unanswered => HOW,
    })
}

async fn withdraw(paths: &Paths) -> crate::Result<&'static str> {
    let credentials = Credentials::load(&paths.credentials()).ok_or(NOT_TRUSTED)?;
    let backend = backend(paths, &credentials).await?.ok_or(NOT_TRUSTED)?;
    let store = Store::open(&paths.store())?;
    Answerer::new(&store, &backend).withdraw().await?;
    Ok(OFF)
}

/// After `nexus-host pair`: asks on a terminal, and says how to answer elsewhere. Never fails the pairing.
pub async fn after_pair(paths: &Paths) {
    let how = if std::io::stdin().is_terminal() {
        How::Ask
    } else {
        How::Tell
    };
    match settle(paths, how).await {
        Ok(line) => println!("{line}"),
        Err(error) => println!("Remote control: {error}"),
    }
}

/// Before `nexus-host login` replaces `old`: Gateway forgets that account's yes while its token still works, and the
/// answer here goes, so the next account is asked. Best effort: a sign-in never fails for it.
pub async fn sign_out(paths: &Paths, old: &Credentials) {
    let Ok(Some(backend)) = backend(paths, old).await else {
        return;
    };
    let Ok(store) = Store::open(&paths.store()) else {
        return;
    };
    if let Err(error) = Answerer::new(&store, &backend).sign_out().await {
        eprintln!("Remote control: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_typed_yes_or_no_answers() {
        assert_eq!(reply(" YES\n"), Some(true));
        assert_eq!(reply("n\n"), Some(false));
        assert_eq!(reply("\n"), None, "Enter leaves it open");
        assert_eq!(reply("later"), None);
    }

    #[test]
    fn the_sign_in_time_is_kept_beside_the_credentials() {
        let dir = tempfile::tempdir().expect("folder");
        let paths = Paths::at(dir.path().to_path_buf());
        assert_eq!(signed_in_at(&paths), None, "no sign-in kept yet");
        mark_signed_in(&paths, 1_800_000_000_000).expect("kept");
        assert_eq!(signed_in_at(&paths), Some(1_800_000_000_000));
    }
}
