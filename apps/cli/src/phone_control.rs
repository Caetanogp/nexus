//! `nexus devices control [on|off]`: this computer's Phone control switch for its `nexus claude` and
//! `nexus codex` sessions, as the desktop app's Settings › Devices › Phone control is the app's. Under approvals and
//! under Gateway's device trust alike, it is off until the person turns it on. The CLI keeps it in its own session log
//! (`session_log::log_path`), because the desktop app's store belongs to the app. Each run reads it at every pass, with the trust its engine follows, so a change reaches running
//! sessions too. Every read here uses that trust as well (`this_computer::read`), so the CLI says what the run does.

use nexus_workbench::session_sync::Identity;
use nexus_workbench::session_sync::control_loop::{cli_control_in, set_cli_control};
use nexus_workbench::store::Store;
use serde_json::json;

use crate::Context;
use crate::cli::Cmd;
use crate::client::Client;
use crate::error::{CliError, Result, usage};
use crate::remote_control;
use crate::this_computer::{self, Trust};

/// What a run with Phone control on lets the phone do.
pub const WHAT: &str = "Your phone can send a message to a `nexus claude` or `nexus codex` session, stop its turn and answer its approvals and questions.";

pub fn control_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    if args.get(1).map(String::as_str) == Some(SAME_NETWORK) {
        return same_network_command(args.get(2).map(String::as_str), cmd);
    }
    let wanted = match args.get(1).map(String::as_str) {
        None | Some("status") => None,
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some(other) => {
            return usage(
                format!("Unknown Phone control setting: {other}."),
                Some("Run `nexus devices control on`, `nexus devices control off` or `nexus devices control`."),
            );
        }
    };
    let identity = identity(&cmd.core, &cmd.config.url)?;
    let trust = this_computer::read(&cmd.core, cmd.ctx, &cmd.config.url, &identity.user);
    let store = Store::open(&crate::session_log::log_path(cmd.ctx)).map_err(CliError::new)?;
    let style = cmd.style;
    if let Some(enabled) = wanted {
        set_cli_control(&store, &identity, enabled).map_err(CliError::new)?;
        // On asks "Enable Remote control on this computer?" (`--yes` answers it); off takes a yes back, as on the
        // desktop.
        let how = remote_control::How::of(cmd.ctx, cmd.json, cmd.has(remote_control::YES_FLAG));
        let note = |line: &str| cmd.ctx.io.err(&style.dim(line));
        // The switch is set: a question Gateway could not settle is said, and does not fail the command.
        if let Err(error) = remote_control::switched(cmd.ctx, cmd.config, enabled, how, &note) {
            note(&error);
        }
    }
    let enabled = cli_control_in(&store, &identity, trust.followed).map_err(CliError::new)?;
    let consent = remote_control::kept(&crate::session_log::log_path(cmd.ctx), &identity);
    let serve = crate::devices_serve::Status::of(cmd.ctx);
    if cmd.json {
        return Ok(cmd.print(&json!({
            "enabled": enabled,
            "remoteControlConsent": consent,
            "trust": this_computer::trust_name(trust.followed),
            "serve": serve.json(),
        })));
    }
    if enabled {
        cmd.out(format!(
            "{} Phone control is on for this computer's terminal sessions.",
            style.ok
        ));
        cmd.out(style.dim(WHAT));
        if consent == Some(true) {
            cmd.out(style.dim(
                "You agreed that Nexus servers hold this computer's sessions. `nexus devices control off` takes it back.",
            ));
        }
    } else {
        cmd.out(format!(
            "{} Phone control is off for this computer's terminal sessions.",
            style.info
        ));
        cmd.out(style.dim("Run `nexus devices control on` to turn it on."));
    }
    for line in needs(cmd.ctx, &cmd.config.url, trust) {
        cmd.out(style.dim(&line));
    }
    cmd.lines(serve.lines(style));
    Ok(0)
}

const SAME_NETWORK: &str = "same-network";

/// `nexus devices control same-network [on|off]`: whether phones on this computer's network reach it straight, without
/// the relay. Off by default. It is kept in the session log; `nexus devices serve` and the runs that host the link
/// follow it, as the desktop app's Devices page switch is the app's.
fn same_network_command(wanted: Option<&str>, cmd: &Cmd) -> Result<i32> {
    let wanted = match wanted {
        None | Some("status") => None,
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some(other) => {
            return usage(
                format!("Unknown same-network setting: {other}."),
                Some("Run `nexus devices control same-network on`, `… off` or `nexus devices control same-network`."),
            );
        }
    };
    let store = Store::open(&crate::session_log::log_path(cmd.ctx)).map_err(CliError::new)?;
    if let Some(on) = wanted {
        nexus_workbench::device_link::set_same_network_in(&store, on).map_err(CliError::new)?;
    }
    let on = nexus_workbench::device_link::same_network_in(&store);
    if cmd.json {
        return Ok(cmd.print(&json!({ "sameNetwork": on })));
    }
    let style = cmd.style;
    if on {
        cmd.out(format!(
            "{} Phones on this computer's network connect to it directly while Remote control is on.",
            style.ok
        ));
    } else {
        cmd.out(format!(
            "{} Phones connect to this computer through the encrypted relay.",
            style.info
        ));
        cmd.out(
            style.dim("Run `nexus devices control same-network on` to let phones on this network connect directly."),
        );
    }
    Ok(0)
}

/// What else Phone control needs on this computer, one line each.
fn needs(ctx: &Context, gateway: &str, trust: Trust) -> Vec<String> {
    let mut lines = Vec::new();
    if trust.waits_for_opt_in() {
        lines.push(format!(
            "Gateway trusts every device you sign in on, and this computer keeps asking for approvals. {}",
            this_computer::OPT_IN
        ));
    }
    if !crate::session_log::enabled(ctx) {
        lines.push(format!(
            "It needs session sync, and {}=0 turns that off here.",
            crate::session_log::SWITCH
        ));
    } else if crate::device_key::kept_in(ctx, gateway).is_none() {
        lines.push("It needs this computer's device key: run `nexus devices pair`.".to_string());
    }
    lines
}

/// Whether Phone control is on for the person signed in to `gateway` with `core`, under the trust this computer follows.
/// Any failure reads as off.
pub fn on(core: &Client, ctx: &Context, gateway: &str) -> bool {
    let Ok(identity) = identity(core, gateway) else {
        return false;
    };
    let trust = this_computer::read(core, ctx, gateway, &identity.user);
    Store::open(&crate::session_log::log_path(ctx))
        .and_then(|store| cli_control_in(&store, &identity, trust.followed))
        .unwrap_or(false)
}

/// The session log's owner, as the run computes it: this Gateway and organization, and the signed-in person.
pub(crate) fn identity(core: &Client, gateway: &str) -> Result<Identity> {
    let whoami = core.get("/v1/auth/whoami")?;
    let tenant = crate::json::s(&whoami, "tenantId").unwrap_or_default();
    let Some(user) = this_computer::person_of(&whoami) else {
        return Err(CliError::hint(
            "Phone control needs a person's sign-in, and this one is not.",
            "Run `nexus login` as yourself. An API key cannot take phone commands.",
        )
        .into());
    };
    Ok(Identity {
        scope: crate::session_log::scope(gateway, tenant),
        user: user.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use nexus_workbench::session_sync::DeviceTrust;

    use super::*;

    fn store() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("nexus-phone-control-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        (Store::open(&dir.join("session-log.sqlite3")).expect("store"), dir)
    }

    #[test]
    fn under_gateway_trust_phone_control_is_off_until_the_person_turns_it_on() {
        let (store, dir) = store();
        let identity = Identity {
            scope: crate::session_log::scope("https://gw.test", "ten_acme"),
            user: "user_ada".into(),
        };
        assert!(!cli_control_in(&store, &identity, DeviceTrust::Gateway).expect("read"));
        set_cli_control(&store, &identity, true).expect("on");
        assert!(cli_control_in(&store, &identity, DeviceTrust::Gateway).expect("read"));
        set_cli_control(&store, &identity, false).expect("off");
        assert!(
            !cli_control_in(&store, &identity, DeviceTrust::Gateway).expect("read"),
            "an explicit off sticks"
        );
        set_cli_control(&store, &identity, true).expect("on");
        assert!(cli_control_in(&store, &identity, DeviceTrust::Gateway).expect("read"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn under_approvals_phone_control_is_off_until_the_person_turns_it_on() {
        let (store, dir) = store();
        let identity = Identity {
            scope: crate::session_log::scope("https://gw.test", "ten_acme"),
            user: "user_ada".into(),
        };
        assert!(!cli_control_in(&store, &identity, DeviceTrust::Approvals).expect("read"));
        set_cli_control(&store, &identity, true).expect("on");
        assert!(cli_control_in(&store, &identity, DeviceTrust::Approvals).expect("read"));
        set_cli_control(&store, &identity, false).expect("off");
        assert!(!cli_control_in(&store, &identity, DeviceTrust::Approvals).expect("read"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
