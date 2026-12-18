//! `nexus devices phone`: connect a phone to this computer, as the desktop's Settings › Devices › Connect phone does.
//! The workbench makes the same signed invitation (`Api::phone_invitation_begin`), shown here as a QR code. The phone
//! scans it with its Connect a computer screen and sends a sealed request. The person compares the phone's code and
//! approves it here (`Api::phone_invitation_approve`), and the phone hears a signed decision. The approval grants the
//! phone this computer (`code_control_device_grants` in the service's store) and turns Phone control on (`nexus devices
//! control`), as the desktop's approval turns Remote control on. Under approvals, `nexus devices serve`
//! takes requests and commands only from a granted phone. Under Gateway's trust every device the person signs in on
//! is trusted, so nothing needs connecting.
//!
//! `list` shows every trusted device that can control this computer, from the person's devices (`GET /v1/devices`): not
//! revoked, not this computer. Each says whether it was connected here, when it last had something run here (every
//! runner's record, `control_records`) and when it was last seen (`GET /v1/devices/presence`, none on an older Gateway).
//! A device connected here that is no longer trusted shows too. `revoke` takes any listed device's control of this
//! computer back, in either trust, and `list` marks it revoked here. Under approvals, connecting it again with its code
//! (`nexus devices phone`) grants it back. Under Gateway's trust, where no code is needed, `grant` does.

use std::collections::HashMap;
use std::time::Duration;

use nexus_client::e2e;
use nexus_workbench::computer::Invitation;
use nexus_workbench::session_sync::DeviceTrust;
use nexus_workbench::session_sync::control_loop::{
    device_grants, regrant_device, revoke_device_grant, revoked_devices, set_cli_control,
};
use nexus_workbench::store::Store;
use serde_json::{Value, json};

use super::{Places, attach, connect, ready};
use crate::cli::Cmd;
use crate::error::{CliError, Result, usage};
use crate::json::{a, js_string, s};
use crate::style::{col, rows_of};

/// How often the connection is checked while the phone scans.
const POLL: Duration = Duration::from_secs(2);

/// The link the QR code holds, as the desktop makes it: the phone app's address with the invitation in its fragment.
pub fn link(invitation: &Invitation, app: Option<&str>) -> std::result::Result<String, String> {
    let bytes = serde_json::to_vec(invitation).map_err(|error| error.to_string())?;
    let base = app.unwrap_or("xyz.nexus.app://connect");
    let address = base.split('#').next().unwrap_or(base);
    Ok(format!("{address}#invite={}", e2e::b64u(&bytes)))
}

/// `nexus devices phone [list|revoke <device-id>|grant <device-id>]`.
pub fn phone_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    match args.get(1).map(String::as_str) {
        None | Some("connect") => connect_phone(cmd),
        Some("list" | "ls") => list(cmd),
        Some("revoke") => revoke(args.get(2).map(String::as_str), cmd),
        Some("grant") => grant(args.get(2).map(String::as_str), cmd),
        Some(other) => usage(
            format!("Unknown phone command: {other}."),
            Some(
                "Run `nexus devices phone`, `nexus devices phone list`, `nexus devices phone revoke <device-id>` or `nexus devices phone grant <device-id>`.",
            ),
        ),
    }
}

/// The trust this computer follows for the signed-in person.
fn trust(cmd: &Cmd, user: &str) -> DeviceTrust {
    crate::this_computer::read(&cmd.core, cmd.ctx, &cmd.config.url, user).followed
}

const GATEWAY_TRUST: &str =
    "Gateway trusts every device you sign in on, so your phone reaches this computer with no code.";

fn connect_phone(cmd: &Cmd) -> Result<i32> {
    let ctx = cmd.ctx;
    let style = cmd.style;
    let identity = crate::phone_control::identity(&cmd.core, &cmd.config.url)?;
    if trust(cmd, &identity.user) == DeviceTrust::Gateway {
        cmd.out(format!("{} {GATEWAY_TRUST}", style.info));
        return Ok(0);
    }
    if !ctx.interactive {
        return Err(CliError::hint(
            "Connecting a phone needs you at this terminal: you compare its code and approve it.",
            "Run `nexus devices phone` in a terminal.",
        )
        .into());
    }
    let (token, device) = ready(cmd)?;
    let places = Places::of(ctx);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| CliError::new(format!("Could not start: {error}")))?;
    let gateway = cmd.config.url.clone();
    runtime.block_on(async {
        let host = connect(&gateway, &token, device, &places, ctx)
            .await
            .map_err(CliError::new)?;
        let api = attach(host, &places).map_err(CliError::new)?;
        let invitation = api.phone_invitation_begin().await.map_err(CliError::new)?;
        let link = link(&invitation, ctx.var("NEXUS_PHONE_APP_URL").as_deref()).map_err(CliError::new)?;
        cmd.out(format!(
            "On your phone, open Settings › Connections › Computers › Connect a computer, and scan this code for \"{}\":",
            invitation.computer_name
        ));
        match crate::devices::qr_lines(&link).filter(|_| ctx.columns.is_none_or(|columns| columns >= 60)) {
            Some(lines) => cmd.lines(lines),
            None => cmd.out(style.dim("This terminal is too narrow for the code. Make it wider, or open the link below on the phone.")),
        }
        cmd.out(style.dim(&format!("Or open this link on the phone: {link}")));
        cmd.out(style.dim("Waiting for the phone (the code works for 5 minutes; Ctrl-C stops)…"));
        let id = invitation.invite_id.clone();
        let status = loop {
            tokio::time::sleep(POLL).await;
            let status = api.phone_invitation_poll(id.clone()).await.map_err(CliError::new)?;
            match status.state.as_str() {
                "approving" => break status,
                "waiting" => continue,
                "expired" => {
                    return Err(CliError::hint(
                        "The connection code expired before a phone scanned it.",
                        "Run `nexus devices phone` to show a new one.",
                    )
                    .into());
                }
                _ => return Err(CliError::new("The connection was cancelled.").into()),
            }
        };
        let (Some(phone), Some(code)) = (status.device_id.clone(), status.code.clone()) else {
            return Err(CliError::new("The phone's request could not be read. Run `nexus devices phone` again.").into());
        };
        let name = status.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| phone.clone());
        cmd.out(format!(
            "{} asks to connect. Check that the phone shows this code: {}",
            style.bold(&name),
            style.bold(&crate::devices::grouped(&code))
        ));
        let question = "Approve phone? [y/N] ";
        if !ctx.io.write(question) {
            cmd.out(question);
        }
        let answer = ctx.io.read_line().unwrap_or_default().trim().to_lowercase();
        if answer != "y" && answer != "yes" {
            let _ = api.phone_invitation_cancel(id).await;
            cmd.out(style.dim("Nothing was approved."));
            return Ok(1);
        }
        let done = api
            .phone_invitation_approve(id, phone, code)
            .await
            .map_err(CliError::new)?;
        if done.state != "connected" {
            return Err(CliError::new("The phone was not connected. Run `nexus devices phone` again.").into());
        }
        // Approving the phone is consent to its control: Phone control turns on, as the desktop's approval turns
        // Remote control on. `nexus devices control off` turns it off again.
        let log = Store::open(&places.log).map_err(CliError::new)?;
        set_cli_control(&log, &identity, true).map_err(CliError::new)?;
        cmd.out(format!(
            "{} Connected {name}. Phone control is on: it can start sessions here while `nexus devices serve` runs.",
            style.ok
        ));
        Ok(0)
    })
}

/// What `list` knows of each device, apart from Gateway's list.
struct Known<'a> {
    /// This computer's own id in the list, when it is one of the person's devices.
    mine: Option<&'a str>,
    /// The devices `nexus devices phone` connected here, oldest first.
    granted: &'a [String],
    /// The devices revoked on this computer (`revoke`), oldest first.
    revoked: &'a [String],
    /// When each last had something run on this computer ([`crate::devices::last_used_here`]).
    used: &'a HashMap<String, i64>,
    /// When each last said it is here ([`crate::devices::last_seen`]); empty when Gateway does not say.
    seen: &'a HashMap<String, i64>,
    now: i64,
}

/// The devices that can control this computer: each trusted device in the person's list but this computer, in the
/// list's order, then any device connected here that is no longer trusted, so `revoke` can take its grant back.
fn phone_rows(listed: &[Value], known: &Known) -> Vec<Value> {
    let row = |id: &str, device: Option<&Value>| {
        let seen = known.seen.get(id).copied();
        json!({
            "id": id,
            "name": device.and_then(|device| s(device, "name")),
            "state": device.map(crate::devices::status).unwrap_or_else(|| "unknown".into()),
            "connectedHere": known.granted.iter().any(|granted| granted == id),
            "revokedHere": known.revoked.iter().any(|revoked| revoked == id),
            "lastUsedAt": known.used.get(id),
            "lastSeenAt": seen,
            "online": seen.is_some_and(|seen| nexus_client::devices::online(seen, known.now)),
        })
    };
    let mut rows: Vec<Value> = listed
        .iter()
        .filter(|device| crate::devices::status(device) == "trusted")
        .filter_map(|device| {
            s(device, "id")
                .filter(|id| Some(*id) != known.mine)
                .map(|id| row(id, Some(device)))
        })
        .collect();
    for id in known.granted {
        if !rows.iter().any(|row| s(row, "id") == Some(id.as_str())) {
            let device = listed.iter().find(|device| s(device, "id") == Some(id.as_str()));
            rows.push(row(id, device));
        }
    }
    rows
}

/// The rows of `list`, and the trust this computer follows.
fn phones(cmd: &Cmd) -> Result<(Vec<Value>, DeviceTrust)> {
    let identity = crate::phone_control::identity(&cmd.core, &cmd.config.url)?;
    let places = Places::of(cmd.ctx);
    let (granted, revoked) = if places.store().is_file() {
        let store = Store::open(&places.store()).map_err(CliError::new)?;
        (
            device_grants(&store, &identity).map_err(CliError::new)?,
            revoked_devices(&store, &identity).map_err(CliError::new)?,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let answer = cmd.core.get(nexus_client::devices::DEVICES)?;
    let listed = a(&answer, "devices");
    let key = crate::device_key::stored(cmd.ctx, &cmd.config.url)?;
    let mine = key
        .as_ref()
        .and_then(|key| listed.iter().find(|device| crate::devices::is_mine(device, key)))
        .and_then(|device| s(device, "id"));
    let now = nexus_workbench::now_ms();
    let rows = phone_rows(
        listed,
        &Known {
            mine,
            granted: &granted,
            revoked: &revoked,
            used: &crate::devices::last_used_here(cmd.ctx),
            seen: &crate::devices::last_seen(cmd, now),
            now,
        },
    );
    Ok((rows, trust(cmd, &identity.user)))
}

/// The table's cells for `row`.
fn phone_cells(row: &Value, now: i64) -> Vec<String> {
    let at = |field: &str| row.get(field).and_then(Value::as_i64);
    vec![
        s(row, "name")
            .filter(|name| !name.is_empty())
            .unwrap_or("-")
            .to_string(),
        js_string(row.get("id")),
        js_string(row.get("state")),
        if row["revokedHere"] == true {
            "revoked"
        } else if row["connectedHere"] == true {
            "yes"
        } else {
            "-"
        }
        .into(),
        crate::devices::last_used_cell(at("lastUsedAt"), now),
        crate::devices::seen_text(at("lastSeenAt"), now),
    ]
}

fn list(cmd: &Cmd) -> Result<i32> {
    let style = cmd.style;
    let (rows, trust) = phones(cmd)?;
    if cmd.json {
        return Ok(cmd.print(&json!({ "phones": rows, "trust": crate::this_computer::trust_name(trust) })));
    }
    if rows.is_empty() {
        cmd.out(format!(
            "{} No other trusted device can control this computer. Run {} to connect a phone.",
            style.info,
            style.cyan("nexus devices phone")
        ));
    } else {
        let now = nexus_workbench::now_ms();
        cmd.lines(crate::style::list(
            style,
            &[
                col("Device"),
                col("Id"),
                col("State"),
                col("Connected here"),
                col("Last used here"),
                col("Last seen"),
            ],
            rows_of(rows.iter().map(|row| phone_cells(row, now)).collect()),
            None,
        ));
    }
    match trust {
        DeviceTrust::Gateway => cmd.out(style.dim(&format!(
            "{GATEWAY_TRUST} Each device needs your yes here: `nexus devices phone grant <device-id>`."
        ))),
        DeviceTrust::Approvals => cmd.out(style.dim(
            "Each device needs your yes here: approve a phone's code, or `nexus devices phone grant <device-id>`.",
        )),
    }
    Ok(0)
}

fn revoke(target: Option<&str>, cmd: &Cmd) -> Result<i32> {
    let Some(target) = target.filter(|id| !id.is_empty()) else {
        return usage(
            "Name the phone to disconnect: nexus devices phone revoke <device-id>.",
            Some("`nexus devices phone list` shows which devices are connected here."),
        );
    };
    let identity = crate::phone_control::identity(&cmd.core, &cmd.config.url)?;
    let places = Places::of(cmd.ctx);
    let granted = places.store().is_file()
        && device_grants(&Store::open(&places.store()).map_err(CliError::new)?, &identity)
            .map_err(CliError::new)?
            .iter()
            .any(|id| id == target);
    // Any device `list` shows can be revoked here, granted or not, so it cannot ask its way back in by itself.
    let revoked = granted || phones(cmd)?.0.iter().any(|row| s(row, "id") == Some(target));
    if revoked {
        std::fs::create_dir_all(&places.dir)
            .map_err(|error| CliError::new(format!("Could not open {}: {error}", places.dir.display())))?;
        revoke_device_grant(&Store::open(&places.store()).map_err(CliError::new)?, &identity, target)
            .map_err(CliError::new)?;
    }
    if cmd.json {
        return Ok(cmd.print(&json!({ "device": target, "revoked": revoked })));
    }
    if !revoked {
        return Err(CliError::hint(
            format!("{target} cannot control this computer."),
            "`nexus devices phone list` shows which devices can control this computer.",
        )
        .into());
    }
    cmd.out(format!(
        "{} {target} can no longer start sessions or send commands here. It stays one of your devices: `nexus devices revoke` removes it everywhere.",
        cmd.style.ok
    ));
    Ok(0)
}

/// The person's yes on this computer: lets one of their trusted devices control it, a device that asks
/// (`nexus devices serve` prints each request) or one revoked here. It leaves Remote control as it is.
fn grant(target: Option<&str>, cmd: &Cmd) -> Result<i32> {
    let Some(target) = target.filter(|id| !id.is_empty()) else {
        return usage(
            "Name the device to allow: nexus devices phone grant <device-id>.",
            Some("`nexus devices phone list` shows your devices that can ask to control this computer."),
        );
    };
    let identity = crate::phone_control::identity(&cmd.core, &cmd.config.url)?;
    let trusted = phones(cmd)?
        .0
        .iter()
        .any(|row| s(row, "id") == Some(target) && s(row, "state") != Some("revoked"));
    if !trusted {
        return Err(CliError::hint(
            format!("{target} is not one of your other devices."),
            "`nexus devices phone list` shows the devices that can control this computer.",
        )
        .into());
    }
    let places = Places::of(cmd.ctx);
    std::fs::create_dir_all(&places.dir)
        .map_err(|error| CliError::new(format!("Could not open {}: {error}", places.dir.display())))?;
    regrant_device(&Store::open(&places.store()).map_err(CliError::new)?, &identity, target).map_err(CliError::new)?;
    if cmd.json {
        return Ok(cmd.print(&json!({ "device": target, "granted": true })));
    }
    cmd.out(format!(
        "{} {target} can control this computer while Remote control is on.",
        cmd.style.ok
    ));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str, state: &str) -> Value {
        json!({ "id": id, "name": name, "state": state })
    }

    #[test]
    fn the_list_is_every_trusted_device_but_this_computer_with_what_this_computer_knows_of_it() {
        let listed = [
            device("dev_cli", "nexus CLI on mac", "trusted"),
            device("dev_phone", "iPhone", "trusted"),
            device("dev_browser", "Chrome", "trusted"),
            device("dev_old", "Old phone", "revoked"),
            device("dev_waiting", "Pixel", "pending"),
            device("dev_gone", "Lost phone", "revoked"),
        ];
        let now = 50 * 60 * 60_000;
        let granted = [
            "dev_phone".to_string(),
            "dev_gone".to_string(),
            "dev_unknown".to_string(),
        ];
        let revoked = ["dev_browser".to_string()];
        let used = HashMap::from([("dev_phone".to_string(), now - 3 * 60_000)]);
        let seen = HashMap::from([
            ("dev_phone".to_string(), now - 10_000),
            ("dev_browser".to_string(), now - 2 * 60 * 60_000),
        ]);
        let rows = phone_rows(
            &listed,
            &Known {
                mine: Some("dev_cli"),
                granted: &granted,
                revoked: &revoked,
                used: &used,
                seen: &seen,
                now,
            },
        );
        let ids: Vec<&str> = rows.iter().filter_map(|row| s(row, "id")).collect();
        assert_eq!(
            ids,
            ["dev_phone", "dev_browser", "dev_gone", "dev_unknown"],
            "trusted ones in the list's order, not this computer, nor a revoked or pending one unless connected here"
        );
        assert_eq!(
            rows[0],
            json!({
                "id": "dev_phone", "name": "iPhone", "state": "trusted", "connectedHere": true, "revokedHere": false,
                "lastUsedAt": now - 3 * 60_000, "lastSeenAt": now - 10_000, "online": true,
            })
        );
        assert_eq!(rows[1]["connectedHere"], false);
        assert_eq!(rows[1]["revokedHere"], true, "revoked on this computer");
        assert_eq!(rows[1]["lastUsedAt"], Value::Null);
        assert_eq!(rows[1]["online"], false);
        assert_eq!(
            rows[2]["state"], "revoked",
            "a grant left to a revoked device, so revoke can take it back"
        );
        assert_eq!(rows[3]["state"], "unknown");
        assert_eq!(rows[3]["name"], Value::Null);
        assert_eq!(
            phone_cells(&rows[0], now),
            ["iPhone", "dev_phone", "trusted", "yes", "3 min ago", "online"]
        );
        assert_eq!(
            phone_cells(&rows[1], now),
            ["Chrome", "dev_browser", "trusted", "revoked", "-", "2 h ago"]
        );
        assert_eq!(
            phone_cells(&rows[3], now),
            ["-", "dev_unknown", "unknown", "yes", "-", "-"]
        );
    }

    #[test]
    fn with_no_key_here_every_trusted_device_is_listed() {
        let listed = [device("dev_phone", "iPhone", "trusted")];
        let none = HashMap::new();
        let rows = phone_rows(
            &listed,
            &Known {
                mine: None,
                granted: &[],
                revoked: &[],
                used: &none,
                seen: &none,
                now: 0,
            },
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["lastSeenAt"], Value::Null, "no presence from an older Gateway");
    }
}
