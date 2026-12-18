//! "Enable Remote control on this computer?" in the CLI: the desktop app's question, words and rules
//! (`nexus_workbench::device_link::consent`), once per account. The CLI asks on a terminal after `nexus auth login`
//! and when `nexus devices serve` starts. Where nobody can be asked, `nexus devices control on --yes` is the person's
//! explicit yes. `nexus devices control off` takes a yes back, and so does `nexus auth logout`. An organization that
//! keeps end-to-end encrypted sessions is never asked.
//!
//! The answer stays in the CLI's session log, beside the Phone control switch: a `nexus claude` run that hosts the
//! link reads it there, and `nexus devices serve` follows it into its own store.

use std::path::Path;

use nexus_client::config::Config;
use nexus_workbench::device_link::consent::{ASK, SIGN_IN_AGAIN, TITLE};
use nexus_workbench::device_link::consent_answer::{Answerer, Standing};
use nexus_workbench::session_sync::{Backend, GatewayBackend};
use nexus_workbench::store::Store;
use serde_json::Value;

use crate::Context;

/// Where the config keeps the last browser sign-in, in Unix ms: a yes needs one within the last 18 hours.
pub const SIGNED_IN_AT: &str = "signedInAt";
/// The flag of `nexus devices control on` that answers yes where nobody can be asked.
pub const YES_FLAG: &str = "yes";

const ON: &str = "Remote control is on: Nexus servers hold this computer's sessions for your other devices.";
const OFF: &str = "Nexus servers do not hold this computer's sessions. `nexus devices control on` asks again.";
const NOT_NOW: &str = "Not answered. `nexus devices control on` asks again.";
const HOW: &str = "Nexus servers hold this computer's sessions only after you agree. Run `nexus devices control on --yes` to agree, or run it on a terminal to be asked.";

/// When the person last signed in with the browser on this CLI, from `config`.
pub fn signed_in_at(config: &Config) -> Option<i64> {
    config.extra.get(SIGNED_IN_AT).and_then(Value::as_i64)
}

/// Keeps `at` as the last browser sign-in in `config`, before the CLI saves it.
pub fn mark_signed_in(config: &mut Config, at: i64) {
    config.extra.insert(SIGNED_IN_AT.into(), at.into());
}

/// How this call settles the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Ask the person on this terminal.
    Ask,
    /// The person's explicit yes (`--yes`).
    Yes,
    /// Nobody to ask: say how to answer.
    Tell,
}

impl How {
    /// Ask on a terminal, else say how to answer. `--yes` answers yes either way.
    pub fn of(ctx: &Context, json: bool, yes: bool) -> How {
        match (yes, ctx.interactive && !json) {
            (true, _) => How::Yes,
            (false, true) => How::Ask,
            (false, false) => How::Tell,
        }
    }
}

/// What a typed reply means: `y` or `yes` agrees, `n` or `no` declines, anything else leaves the question open.
pub fn reply(line: Option<&str>) -> Option<bool> {
    match line.map(|line| line.trim().to_ascii_lowercase()).as_deref() {
        Some("y" | "yes") => Some(true),
        Some("n" | "no") => Some(false),
        _ => None,
    }
}

fn prompt(ctx: &Context) -> Option<bool> {
    let question = format!("{TITLE}\n{ASK}\nEnable it? [y/n, Enter: not now] ");
    if !ctx.io.write(&question) {
        ctx.io.err(&question);
    }
    reply(ctx.io.read_line().as_deref())
}

/// Settles the question for `backend`'s account, with the answer kept in `log` (the CLI's session log). Says each
/// outcome through `say`. An open question is asked once more each time; a kept answer is not asked again, except
/// that `--yes` turns a no into a yes. The answer, or None when the question stays open or is not for this account.
pub async fn settle(
    ctx: &Context,
    config: &Config,
    log: &Store,
    backend: &dyn Backend,
    how: How,
    say: &dyn Fn(&str),
) -> Result<Option<bool>, String> {
    let answerer = Answerer::new(log, backend);
    match answerer.standing().await? {
        Standing::EndToEnd => return Ok(None),
        Standing::Answered(answer) if answer || how != How::Yes => return Ok(Some(answer)),
        Standing::Answered(_) | Standing::Unanswered => {}
    }
    let accept = match how {
        How::Yes => true,
        How::Tell => {
            say(HOW);
            return Ok(None);
        }
        How::Ask => match prompt(ctx) {
            Some(accept) => accept,
            None => {
                say(NOT_NOW);
                return Ok(None);
            }
        },
    };
    answerer
        .answer(accept, signed_in_at(config))
        .await
        .map_err(|error| match error.as_str() {
            SIGN_IN_AGAIN => format!("{SIGN_IN_AGAIN} Run `nexus auth login`."),
            _ => error,
        })?;
    say(if accept { ON } else { OFF });
    Ok(Some(accept))
}

/// The person's answer kept in `log` for `identity`. None: not answered.
pub fn kept(log: &Path, identity: &nexus_workbench::session_sync::Identity) -> Option<bool> {
    let store = Store::open(log).ok()?;
    nexus_workbench::device_link::consent_answer::kept_in(&store, identity)
        .ok()
        .flatten()
}

/// This CLI's backend for `token` on `gateway`, as `nexus devices serve` connects it. None when the CLI does not sync
/// here: session sync off, no device key, or a credential that is not a person's.
pub async fn backend(ctx: &Context, gateway: &str, token: &str) -> Option<GatewayBackend> {
    if !crate::session_log::enabled(ctx) || !crate::session_log::allow_local_cache() {
        return None;
    }
    let device = crate::device_key::stored(ctx, gateway).ok().flatten()?;
    crate::devices_serve::backend(gateway, token, device, &crate::session_log::keys_path(ctx))
        .await
        .ok()
}

/// Runs `work` on a runtime of its own: the CLI's commands are not async.
fn on_runtime<T>(work: impl std::future::Future<Output = T>) -> Option<T> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    Some(runtime.block_on(work))
}

/// After a browser sign-in: asks the question on a terminal, once per account. A failure never fails the sign-in.
pub fn after_sign_in(ctx: &Context, config: &Config, say: &dyn Fn(&str)) {
    let (Some(token), true) = (config.api_key.as_deref(), ctx.interactive) else {
        return;
    };
    let Ok(log) = Store::open(&crate::session_log::log_path(ctx)) else {
        return;
    };
    on_runtime(async {
        let backend = backend(ctx, &config.url, token).await?;
        if let Err(error) = settle(ctx, config, &log, &backend, How::Ask, say).await {
            say(&error);
        }
        Some(())
    });
}

/// `nexus devices control on|off`: settles the question for an `on` (`how`), and takes a yes back for an `off`.
pub fn switched(ctx: &Context, config: &Config, on: bool, how: How, say: &dyn Fn(&str)) -> Result<(), String> {
    let Some(token) = config.api_key.as_deref() else {
        return Ok(());
    };
    let log = Store::open(&crate::session_log::log_path(ctx))?;
    on_runtime(async {
        let Some(backend) = backend(ctx, &config.url, token).await else {
            return Ok(());
        };
        if on {
            return settle(ctx, config, &log, &backend, how, say).await.map(|_| ());
        }
        if Answerer::new(&log, &backend).withdraw().await? {
            say("Nexus servers no longer hold this computer's sessions.");
        }
        Ok(())
    })
    .unwrap_or(Ok(()))
}

/// Before `nexus auth logout` revokes the token: Gateway forgets a yes, and the answer here goes, so the next sign-in
/// asks again. Best effort: a sign-out never waits on it for long, and never fails for it.
pub fn sign_out(ctx: &Context, config: &Config) {
    let Some(token) = config.api_key.as_deref() else {
        return;
    };
    let Ok(log) = Store::open(&crate::session_log::log_path(ctx)) else {
        return;
    };
    on_runtime(async {
        let backend = backend(ctx, &config.url, token).await?;
        if let Err(error) = Answerer::new(&log, &backend).sign_out().await {
            ctx.io.err(&format!("Remote control: {error}"));
        }
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_typed_yes_or_no_answers() {
        assert_eq!(reply(Some(" Yes ")), Some(true));
        assert_eq!(reply(Some("n")), Some(false));
        assert_eq!(reply(Some("")), None, "Enter leaves it open");
        assert_eq!(reply(Some("sure")), None);
        assert_eq!(reply(None), None, "end of input is no answer");
    }
}
