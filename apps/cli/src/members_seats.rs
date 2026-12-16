//! The seats invitations need, in an organization whose seats have a limit. The dry run says how many more seats the
//! invitations need. Someone who may buy them is asked on a terminal (`--add-seats` answers yes); the send then buys
//! them (`addSeats`). Without a terminal and without `--add-seats`, nothing is sent and the command fails. Anyone else
//! is told who can add seats.

use nexus_client::invite_seats::{self as seats, BILLING_PERMISSION, InviteSeats, Step};

use crate::cli::Cmd;
use crate::error::{CliError, Result};
use crate::json::{a, s};

/// Whether this person may buy seats (`org.billing`). A failed read counts as no: Gateway checks again on the send.
fn can_bill(cmd: &Cmd) -> bool {
    cmd.core
        .get(nexus_client::account::TENANT)
        .map(|me| {
            a(&me, "permissions")
                .iter()
                .any(|held| held.as_str() == Some(BILLING_PERMISSION))
        })
        .unwrap_or(false)
}

/// Whether Nexus sets the seats (`source: "grant"`). A failed read counts as no.
fn grant(cmd: &Cmd) -> bool {
    cmd.core
        .get(nexus_client::billing::ORG_SEATS)
        .map(|seats| s(&seats, "source") == Some("grant"))
        .unwrap_or(false)
}

/// What to do for invitations that need `need.needed` more seats.
pub fn step(cmd: &Cmd, need: &InviteSeats) -> Step {
    let can_bill = can_bill(cmd);
    let grant = !(can_bill && need.can_buy) && grant(cmd);
    seats::step(Some(need), can_bill, grant)
}

/// Ask whether to buy the seats the invitations need: `Ok(())` to buy them, an error to send nothing. `yes` is
/// `--add-seats`. On a terminal (and not `--json`) the numbers print and the question waits for y/N.
pub fn confirm(cmd: &Cmd, need: &InviteSeats, emails: &[String], yes: bool) -> Result<()> {
    let body = seats::buy_body(&seats::who(emails), need);
    match step(cmd, need) {
        Step::Send => return Ok(()),
        Step::Blocked(why) => return Err(CliError::hint(why, body).into()),
        Step::Buy(_) => {}
    }
    if yes {
        if !cmd.json {
            cmd.out(cmd.style.dim(&body));
        }
        return Ok(());
    }
    if !cmd.ctx.interactive || cmd.json {
        return Err(CliError::hint(
            format!("No seat is free. {body}"),
            "Run it again with --add-seats to buy the seats and send. Nothing was sent.",
        )
        .into());
    }
    cmd.out(&body);
    let question = seats::buy_question(need);
    if !cmd.ctx.io.write(&question) {
        cmd.out(&question);
    }
    let answer = cmd.ctx.io.read_line().unwrap_or_default().trim().to_lowercase();
    if answer == "y" || answer == "yes" {
        Ok(())
    } else {
        Err(CliError::new("Nothing was sent.").into())
    }
}
