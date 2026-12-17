//! `nexus devices share`: the devices waiting for your session keys on this computer.
//!
//! When a device joins your trusted devices, this computer's session sync gives it no key until you answer here
//! (`nexus_workbench::session_sync::holder_notice`). The command shows each waiting device's name and code. You
//! compare the code with the one that device shows for itself, then allow or refuse it. A refused device gets no key
//! from this computer. A device answered once is not asked about again, unless it comes back with other keys.
//!
//! The answers live in this CLI's session sync key store, which `nexus devices serve` and `nexus claude` read. The
//! desktop app keeps its own, and asks in Settings › Devices.

use nexus_workbench::session_sync::KeyStore;
use nexus_workbench::session_sync::approver;
use nexus_workbench::session_sync::holder_notice::{self, AnswerError, Choice, Notice, copy};
use serde_json::{Value, json};

use crate::cli::Cmd;
use crate::error::{CliError, Result, usage};
use crate::json::s;
use crate::style::{Style, pad_end};

pub const SHARE_COMMAND: (&str, &str) = (
    "share [<device-id> [--code C | --refuse]] [--json]",
    "The devices waiting for your session keys on this computer. Compare each one's code with the code it shows for itself, then allow or refuse it. This computer gives a device none of your session keys until you allow it",
);

fn choice_text(choice: Choice) -> &'static str {
    match choice {
        Choice::Pending => "waiting",
        Choice::Accepted => "allowed",
        Choice::Refused => "refused",
    }
}

fn notice_json(notice: &Notice) -> Value {
    json!({ "id": notice.id, "name": notice.name, "code": notice.code, "state": choice_text(notice.choice) })
}

/// The key store and the person's owner key for this sign-in.
fn open(cmd: &Cmd) -> Result<(KeyStore, String)> {
    let whoami = cmd.core.get("/v1/auth/whoami")?;
    let Some(person) = s(&whoami, "userId").filter(|user| !user.is_empty()) else {
        return Err(CliError::hint(
            "Session sync needs a person's sign-in, and this one is not.",
            "Run `nexus login` as yourself.",
        )
        .into());
    };
    let owner = approver::owner(cmd.core.base(), person);
    let store = KeyStore::open(&crate::session_log::keys_path(cmd.ctx)).map_err(CliError::new)?;
    Ok((store, owner))
}

/// The notice for one device, as every shell words it: the title, its name and code, what it means and how to check.
pub(crate) fn notice_lines(style: &Style, notice: &Notice) -> Vec<String> {
    let name = if notice.name.is_empty() {
        "Unnamed device"
    } else {
        notice.name.as_str()
    };
    vec![
        format!("{} {}", style.warn, copy::TITLE),
        String::new(),
        format!("  {}{}", pad_end("Device", 8), style.bold(name)),
        format!(
            "  {}{}",
            pad_end("Code", 8),
            style.bold(&crate::devices::grouped(&notice.code))
        ),
        format!("  {}{}", pad_end("Id", 8), notice.id),
        String::new(),
        copy::ABOUT.to_string(),
        notice.compare().to_string(),
    ]
}

/// One line for `nexus devices list` and `serve` when devices wait, or none.
pub(crate) fn waiting_line(style: &Style, waiting: usize) -> Option<String> {
    (waiting > 0).then(|| {
        format!(
            "{} {waiting} device{} waiting for your session keys: {}",
            style.warn,
            if waiting == 1 { " is" } else { "s are" },
            style.cyan("nexus devices share")
        )
    })
}

/// How many devices wait for the person's answer in this CLI's key store. None when it cannot be read.
pub(crate) fn waiting_count(cmd: &Cmd) -> Option<usize> {
    let (store, owner) = open(cmd).ok()?;
    holder_notice::waiting(&store, &owner).ok().map(|waiting| waiting.len())
}

pub fn share_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let (store, owner) = open(cmd)?;
    let failed = |error: AnswerError| CliError::new(error.message());
    if let Some(id) = args.get(1) {
        return answer_one(cmd, &store, &owner, id);
    }
    let all = holder_notice::all(&store, &owner).map_err(failed)?;
    if cmd.json {
        let devices: Vec<Value> = all.iter().map(notice_json).collect();
        return Ok(cmd.print(&json!({ "devices": devices })));
    }
    let waiting: Vec<&Notice> = all.iter().filter(|notice| notice.choice == Choice::Pending).collect();
    if waiting.is_empty() {
        cmd.out(format!("{} {}", cmd.style.ok, copy::NONE_WAITING));
        return Ok(0);
    }
    for notice in waiting {
        cmd.lines(notice_lines(cmd.style, notice));
        if !cmd.ctx.interactive {
            cmd.out(format!(
                "Allow it: nexus devices share {} --code <its code>. Refuse it: nexus devices share {} --refuse",
                notice.id, notice.id
            ));
            cmd.out(String::new());
            continue;
        }
        let question = "Allow this device? [y]es, [n]o, or Enter to decide later: ";
        if !cmd.ctx.io.write(question) {
            cmd.out(question);
        }
        let reply = cmd.ctx.io.read_line().unwrap_or_default().trim().to_lowercase();
        let allow = match reply.as_str() {
            "y" | "yes" => true,
            "n" | "no" => false,
            _ => {
                cmd.out(String::new());
                continue;
            }
        };
        // The code is the one just shown: an answer counts only for the keys behind it.
        holder_notice::answer(&store, &owner, &notice.id, &notice.code, allow).map_err(failed)?;
        let done = if allow { copy::ALLOWED } else { copy::REFUSED };
        cmd.out(format!("{} {done}", cmd.style.ok));
        cmd.out(String::new());
    }
    Ok(0)
}

/// `share <device-id> --code C` allows it, `--refuse` refuses it. Allowing needs the code: a script must have compared it.
fn answer_one(cmd: &Cmd, store: &KeyStore, owner: &str, id: &str) -> Result<i32> {
    let failed = |error: AnswerError| CliError::new(error.message());
    let refuse = cmd.has("refuse");
    let code = cmd.flag_set_str("code");
    let code = match (refuse, code) {
        (true, Some(_)) => return usage("Use --code or --refuse, not both.", None),
        (false, None) => {
            return usage(
                "Give the code that device shows for itself: --code <code>. Or refuse it: --refuse.",
                Some("Run `nexus devices share` to see each waiting device's code."),
            );
        }
        (false, Some(code)) => code,
        // Refusing gives nothing away, so it needs no code: the recorded one stands for it.
        (true, None) => {
            holder_notice::all(store, owner)
                .map_err(failed)?
                .into_iter()
                .find(|notice| notice.id == id)
                .ok_or_else(|| failed(AnswerError::Unknown))?
                .code
        }
    };
    let notice = holder_notice::answer(store, owner, id, &code, !refuse).map_err(failed)?;
    if cmd.json {
        return Ok(cmd.print(&notice_json(&notice)));
    }
    let done = if refuse { copy::REFUSED } else { copy::ALLOWED };
    cmd.out(format!("{} {done}", cmd.style.ok));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(name: &str) -> Notice {
        Notice {
            id: "dev_phone".into(),
            name: name.into(),
            code: "ABCDEFGHIJKLMNOP".into(),
            choice: Choice::Pending,
            recovery: false,
        }
    }

    #[test]
    fn the_notice_names_the_device_and_shows_its_code_in_groups() {
        let lines = notice_lines(&Style::new(false), &notice("Ada's phone")).join("\n");
        assert!(lines.contains(copy::TITLE));
        assert!(lines.contains("Ada's phone"));
        assert!(lines.contains("ABCD EFGH IJKL MNOP"));
        assert!(lines.contains("dev_phone"));
        assert!(lines.contains(copy::COMPARE));
        // Gateway gave no name: the notice still shows the code to compare.
        let unnamed = notice_lines(&Style::new(false), &notice("")).join("\n");
        assert!(unnamed.contains("Unnamed device"));
        // A recovery key shows no code on any screen: the notice says so instead of asking to compare.
        let recovery = Notice {
            recovery: true,
            ..notice("passkey")
        };
        let lines = notice_lines(&Style::new(false), &recovery).join("\n");
        assert!(lines.contains(copy::COMPARE_RECOVERY) && !lines.contains(copy::COMPARE));
    }

    #[test]
    fn the_list_says_how_many_devices_wait_and_nothing_when_none_do() {
        let style = Style::new(false);
        assert_eq!(waiting_line(&style, 0), None);
        assert!(waiting_line(&style, 1).expect("one").contains("1 device is waiting"));
        assert!(waiting_line(&style, 2).expect("two").contains("2 devices are waiting"));
    }

    #[test]
    fn the_json_names_each_state() {
        let mut shown = notice("Ada's phone");
        assert_eq!(notice_json(&shown)["state"], "waiting");
        shown.choice = Choice::Accepted;
        assert_eq!(notice_json(&shown)["state"], "allowed");
        shown.choice = Choice::Refused;
        assert_eq!(notice_json(&shown)["state"], "refused");
    }
}
