use std::path::PathBuf;

use nexus_workbench::accounts;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::usage::report::{Reason, Status, UsageReport};
use nexus_workbench::usage::standalone_report;

use crate::Context;
use crate::args::Args;
use crate::error::{CliError, Result};

pub(crate) const COMMAND: &str = "usage";
pub(crate) const SYNOPSIS: &str = "nexus usage [agent] [--model M] [--json]";

pub(crate) fn command(words: &[String], args: &Args, json: bool, ctx: &Context) -> Result<i32> {
    if words.len() > 1
        || args.flags.keys().any(|name| name != "model")
        || args
            .booleans
            .iter()
            .any(|name| !matches!(name.as_str(), "json" | "no-color"))
        || args.flag("model").is_some_and(|model| model.trim().is_empty())
    {
        return Err(CliError::usage("Invalid usage arguments.", Some(SYNOPSIS)).into());
    }

    let agent = words
        .first()
        .map(|word| {
            let coding_id = nexus_client::agent_entries::Agent::parse_named(word).map(|agent| agent.as_str());
            SessionAgent::parse(coding_id.unwrap_or(word))
                .ok_or_else(|| CliError::usage("Choose a known session agent.", None))
        })
        .transpose()?;

    let path = |name: &str| ctx.var(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let home = path("HOME").or_else(|| path("USERPROFILE"));
    let data = accounts::desktop_data_dir(home.as_deref(), &path);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| CliError::new("Nexus could not start the quota check."))?;
    let report = runtime.block_on(standalone_report(
        data.as_deref(),
        &ctx.cwd,
        &ctx.env,
        agent,
        args.flag("model"),
    ));
    runtime.shutdown_background();

    if json {
        let output = serde_json::to_string_pretty(&report)
            .map_err(|_| CliError::new("Nexus could not format the quota report."))?;
        ctx.io.out(&output);
    } else {
        print(&report, ctx);
    }
    Ok(0)
}

fn print(report: &UsageReport, ctx: &Context) {
    ctx.io.out(&format!(
        "Checked {} UTC",
        report.checked_at.format("%Y-%m-%d %H:%M:%S")
    ));
    for row in &report.agents {
        let plan = row.plan.map(|plan| format!(" · {plan}")).unwrap_or_default();
        let left = row
            .left_percent
            .map(|left| format!(" · {left:.0}% left"))
            .unwrap_or_default();
        let reset = reset_at(row.resets_at.map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string()));
        ctx.io.out(&format!(
            "{} / {}{plan} · {}{left}{reset}",
            row.agent.as_str(),
            row.account,
            status(row.status),
        ));
        for limit in &row.limits {
            let models = if limit.models.is_empty() {
                String::new()
            } else {
                format!(" ({})", limit.models.join(", "))
            };
            let reset = reset_at(limit.resets_at.map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string()));
            ctx.io.out(&format!(
                "  {}{models} · {:.0}% left{reset}",
                limit.label, limit.left_percent
            ));
        }
        if let Some(resets) = row.resets_available {
            ctx.io.out(&format!("  Banked resets available · {resets}"));
        }
        if let Some(note) = report.login_note(row) {
            ctx.io.out(&format!("  {note}"));
        }
    }
    for note in report.shared_notes() {
        ctx.io.out(note);
    }
}

fn reset_at(time: Option<String>) -> String {
    time.map(|at| format!(" · resets {at}")).unwrap_or_default()
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Ok => "available",
        Status::Low => "low",
        Status::Exhausted => "exhausted",
        Status::Unknown(reason) => match reason {
            Reason::SignedOut => "signed out",
            Reason::ApiKey => "API key login",
            Reason::Unsupported => "quota check unsupported",
            Reason::Failed => "quota check failed",
            Reason::GoogleCloud => "Google Cloud quota unavailable",
            Reason::Unavailable => "quota unavailable",
            Reason::Expired => "reading expired",
            Reason::NoReader => "no quota reader",
            Reason::NotInstalled => "agent missing",
            Reason::ModelUnmatched => "no matching quota group",
            Reason::NotRead => "no reading",
        },
    }
}
