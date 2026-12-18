//! `nexus devices notices` and `nexus devices reset`: the new-device notices Gateway keeps open for 7 days, and the
//! device reset an owner or an admin starts for a person who lost every device and has no recovery key.
//!
//! - `notices` lists the open notices, without this computer's own.
//! - `reset status` shows the open reset. `reset cancel` cancels it with this trusted computer's signature.
//! - `reset claim --code <code>` registers this computer as the person's new first device with the admin's one-time
//!   code. Its key is kept as `pair` keeps it (`device_key.rs`); a key Gateway lists already is replaced first.

use nexus_client::devices::{self as routes, Notice, Reset};
use nexus_client::e2e;
use serde_json::{Value, json};

use crate::cli::Cmd;
use crate::devices::{device_name, is_mine, status};
use crate::error::{CliError, Error, Result, usage};
use crate::json::{a, js_string, s};

/// `nexus devices notices`.
pub fn notices_command(cmd: &Cmd) -> Result<i32> {
    let style = cmd.style;
    let answer = cmd.core.get(routes::NOTICES)?;
    let listed = routes::notices(&answer, None);
    let own = if listed.is_empty() {
        None
    } else {
        this_device(cmd)?.map(|device| js_string(device.get("id")))
    };
    let shown: Vec<Notice> = listed
        .into_iter()
        .filter(|notice| Some(&notice.device_id) != own.as_ref())
        .collect();
    if cmd.json {
        let rows: Vec<Value> = shown
            .iter()
            .map(|notice| {
                json!({
                    "deviceId": notice.device_id, "name": notice.name, "country": notice.country,
                    "createdAt": notice.created_at, "state": notice.state,
                })
            })
            .collect();
        return Ok(cmd.print(&json!({ "notices": rows })));
    }
    if shown.is_empty() {
        cmd.out(format!("{} No new devices in the last 7 days.", style.info));
        return Ok(0);
    }
    let now = nexus_workbench::now_ms();
    for notice in &shown {
        cmd.out(format!("{} {} ({})", style.warn, notice.line(now), notice.device_id));
    }
    cmd.out(style.dim(
        "Not you? Run `nexus devices revoke <device-id>`. Close a notice from a trusted device's Settings › Devices.",
    ));
    Ok(0)
}

/// `nexus devices reset [status|claim|cancel]`.
pub fn reset_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    match args.get(1).map(String::as_str) {
        None | Some("status") => reset_status(cmd),
        Some("claim") => reset_claim(cmd),
        Some("cancel") => reset_cancel(cmd),
        Some(other) => usage(
            format!("Unknown reset command: {other}."),
            Some(
                "Run `nexus devices reset`, `nexus devices reset claim --code <code>` or `nexus devices reset cancel`.",
            ),
        ),
    }
}

fn open_reset(cmd: &Cmd) -> Result<Option<Reset>> {
    Ok(routes::open_reset(&cmd.core.get(routes::RESET)?))
}

fn reset_json(reset: Option<&Reset>) -> Value {
    json!({ "reset": reset.map(|reset| json!({
        "id": reset.id, "state": reset.state, "createdAt": reset.created_at, "readyAt": reset.ready_at,
        "expiresAt": reset.expires_at,
    })) })
}

/// A time as RFC 3339, in UTC.
fn when(at_ms: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(at_ms) * 1_000_000)
        .ok()
        .and_then(|at| at.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_default()
}

fn reset_status(cmd: &Cmd) -> Result<i32> {
    let style = cmd.style;
    let reset = open_reset(cmd)?;
    if cmd.json {
        return Ok(cmd.print(&reset_json(reset.as_ref())));
    }
    let Some(reset) = reset else {
        cmd.out(format!("{} No device reset is open for you.", style.info));
        return Ok(0);
    };
    cmd.out(format!(
        "{} An admin started a reset of your devices. It is ready at {}.",
        style.warn,
        when(reset.ready_at)
    ));
    cmd.out(style.dim(
        "Not you? Run `nexus devices reset cancel` on a trusted device. Lost every device? Run `nexus devices reset claim --code <code>` with your admin's code after that time.",
    ));
    Ok(0)
}

/// This computer's row in Gateway's list, when it has a key and Gateway lists it.
fn this_device(cmd: &Cmd) -> Result<Option<Value>> {
    let Some(key) = crate::device_key::stored(cmd.ctx, &cmd.config.url)? else {
        return Ok(None);
    };
    let listed = cmd.core.get(routes::DEVICES)?;
    Ok(a(&listed, "devices")
        .iter()
        .find(|device| is_mine(device, &key))
        .cloned())
}

fn reset_cancel(cmd: &Cmd) -> Result<i32> {
    let style = cmd.style;
    let gateway = cmd.config.url.clone();
    let Some(reset) = open_reset(cmd)? else {
        return Err(CliError::new("No device reset is open for you.").into());
    };
    let key = crate::device_key::stored(cmd.ctx, &gateway)?;
    let me = this_device(cmd)?.filter(|device| status(device) == "trusted");
    let (Some(key), Some(me)) = (key, me) else {
        return Err(CliError::hint(
            "Only a trusted device can cancel a reset, and this computer is not one.",
            "Cancel it from a trusted device (Settings › Devices), or ask your admin to cancel it.",
        )
        .into());
    };
    let message = e2e::reset_cancel_message(&reset.id).map_err(|error| CliError::new(error.to_string()))?;
    let canceled = cmd
        .core
        .post(
            routes::RESET_CANCEL,
            json!({ "resetId": reset.id, "deviceId": js_string(me.get("id")), "signature": e2e::b64u(&key.sign(&message)) }),
        )
        .map_err(worded)?;
    if cmd.json {
        return Ok(cmd.print(&json!({ "reset": canceled })));
    }
    cmd.out(format!(
        "{} The reset is canceled. Your devices stay as they are.",
        style.ok
    ));
    Ok(0)
}

pub(crate) fn reset_claim(cmd: &Cmd) -> Result<i32> {
    let style = cmd.style;
    let Some(code) = cmd.flag_set_str("code").filter(|code| !code.trim().is_empty()) else {
        return usage(
            "Enter your one-time code with nexus devices recover --code <code>.",
            Some("`nexus devices reset` shows when it is ready."),
        );
    };
    let Some(reset) = open_reset(cmd)? else {
        return Err(CliError::hint(
            "No device reset is open for you.",
            "Ask an owner or an admin of your organization to start one.",
        )
        .into());
    };
    let gateway = cmd.config.url.clone();
    // The claim registers keys Gateway does not know: a key it lists already, in any state, is replaced.
    if let Some(device) = this_device(cmd)? {
        if status(&device) == "trusted" {
            return Err(CliError::hint(
                "This computer is a trusted device already, so it needs no reset.",
                "Run `nexus devices reset cancel` if you did not ask for it.",
            )
            .into());
        }
        crate::device_key::forget(cmd.ctx, &gateway)?;
    }
    let (key, _) = crate::device_key::load_or_create(cmd.ctx, &gateway)?;
    let name = cmd.flag_set_str("name").unwrap_or_else(|| device_name(cmd.ctx));
    let device = cmd
        .core
        .post(
            routes::RESET_CLAIM,
            json!({
                "resetId": reset.id,
                "claimCode": code.trim(),
                "name": name,
                "encryptionKey": e2e::b64u(&key.encryption_key()),
                "signingKey": e2e::b64u(&key.signing_key()),
            }),
        )
        .map_err(worded)?;
    // The next run asks Gateway again whether this computer can sync.
    crate::this_computer::forget(cmd.ctx, &gateway);
    if cmd.json {
        return Ok(cmd.print(&json!({ "device": device, "keyIn": crate::device_key::kept_in(cmd.ctx, &gateway) })));
    }
    cmd.out(format!(
        "{} This computer is your trusted device now: {}.",
        style.ok,
        s(&device, "name").unwrap_or(&name)
    ));
    cmd.out(style.dim("Approve your other devices from here: `nexus devices pair` on each, then approve it here."));
    Ok(0)
}

/// Gateway's refusal in a person's words ([`routes::refusal_text`]), else as it is.
fn worded(error: Error) -> Error {
    match &error {
        Error::Core(core) => match core.code.as_deref().and_then(routes::refusal_text) {
            Some(text) => CliError::new(text).into(),
            None => error,
        },
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    #[test]
    fn a_reset_reads_as_json_with_its_times() {
        let reset = routes::reset(&json!({
            "id": "dr_1", "state": "waiting", "createdAt": 0, "readyAt": 3_600_000, "expiresAt": 86_400_000,
            "claimCode": "ABCDE-FGHJK",
        }))
        .expect("reset");
        let value = reset_json(Some(&reset));
        assert_eq!(value["reset"]["id"], "dr_1");
        assert_eq!(value["reset"]["readyAt"], 3_600_000);
        assert!(
            value["reset"].get("claimCode").is_none(),
            "the code is the admin's to give"
        );
        assert_eq!(reset_json(None), json!({ "reset": null }));
        assert_eq!(when(3_600_000), "1970-01-01T01:00:00Z");
    }

    #[test]
    fn a_known_refusal_is_worded_and_another_kept() {
        let refused = |code: &str| {
            Error::from(CoreError {
                status: 403,
                message: "raw".into(),
                code: Some(code.into()),
                interval: None,
                details: None,
            })
        };
        match worded(refused("invalid_claim_code")) {
            Error::Cli(cli) => assert!(cli.message.contains("Five wrong codes")),
            other => panic!("{other:?}"),
        }
        match worded(refused("forbidden")) {
            Error::Core(core) => assert_eq!(core.message, "raw"),
            other => panic!("{other:?}"),
        }
    }
}
