//! `nexus bots`: bots, the agents that stick around. A bot has a name, a job, its own memory, the triggers that wake it,
//! a model and an owner (you, or the company). Nexus is the bot every account starts with: it can be paused, but not
//! deleted or renamed. Bots are flat: no bot has a parent, and a bot another bot made belongs to its person or company.
//! And `nexus policy bots`, the organization's Bots policy.
//!
//! Shown when the Gateway serves bots: its whoami says so (`features.bots`), which it does only with its own
//! `NEXUS_BOTS` on. The client's `NEXUS_BOTS` overrides it: on shows them whatever the Gateway says, off hides them, and
//! unset follows the Gateway. A Gateway with bots off answers 404, and one whose bot routes are not built yet answers
//! 501: either way the command says bots are not available yet.

use std::time::Duration;

use serde_json::{Value, json};

use crate::Context;
use crate::cli::{Cmd, cli_client_with_timeout};
use crate::client::enc;
use crate::config::Config;
use crate::error::{CliError, Error, Result, usage};
use crate::json::{js_string, s};
use crate::service_accounts::asked;
use crate::style::{Style, kv, pad_end, pairs};

/// The switch, the Gateway's own name for it.
pub const VARIABLE: &str = nexus_client::bots::SWITCH;

/// Whether bots are on: the switch when it says on or off ([`nexus_client::bots::switch`]), else the Gateway's whoami
/// with this sign-in ([`nexus_client::bots::served`]). Signed out, or with no answer from the Gateway: off. Only
/// `nexus bots` and `nexus policy bots` ask, so no other command waits on the Gateway.
pub fn enabled(ctx: &Context, config: &Config) -> bool {
    if let Some(on) = nexus_client::bots::switch(ctx.var(VARIABLE).as_deref()) {
        return on;
    }
    config.api_key.as_deref().is_some_and(|key| {
        cli_client_with_timeout(&config.url, Some(key), WHOAMI_TIMEOUT)
            .get(nexus_client::devices::WHOAMI)
            .is_ok_and(|whoami| nexus_client::bots::served(&whoami))
    })
}

/// How long `nexus bots` waits for the Gateway's whoami before it reads bots as off.
const WHOAMI_TIMEOUT: Duration = Duration::from_secs(10);

/// The stable `--json` code of a refusal that means the Gateway does not serve this yet.
pub const UNAVAILABLE_CODE: &str = "bots_unavailable";

const CREATE_USAGE: &str = "Usage: nexus bots create --name <name> --job <text> [--agent <agent>] [--owner person|company] [--model <model>] [--runs-on cloud|byoc] [--runner <id>] [--projects a,b] [--skills a,b] [--connectors a,b] [--private] [--trust <level>] [--runs-per-hour <n>] [--max-workers <n>] --yes";
const EDIT_USAGE: &str = "Usage: nexus bots edit <id> [--name <name>] [--job <text>] [--model <model>|none] [--projects a,b] [--skills a,b] [--connectors a,b] [--private|--audience projects] [--trust <level>] [--runs-per-hour <n>] [--max-workers <n>]";
const POLICY_USAGE: &str = "Usage: nexus policy bots [show] [--team <slug>] | bots set [--enabled on|off] [--trust-cap <level>] [--cross-owner-messaging on|off] [--team <slug>]";
const TRUST_LEVELS: [&str; 4] = ["never", "ask_first", "replies", "trusted"];

/// `nexus bots`'s subcommands, for its help.
pub const BOT_COMMANDS: &[(&str, &str)] = &[
    (
        "list",
        "The bots you can see: yours, Nexus first, and your projects' bots that are not private",
    ),
    (
        "show <id>",
        "A bot: its job, owner, agent, projects, trust, limits and state",
    ),
    (
        "create --name <name> --job <text> [--agent <agent>] … --yes",
        "Create a bot; without --yes it says what it would create and creates nothing",
    ),
    (
        "edit <id> [--name …] [--job …] [--trust …] …",
        "Change a bot; Nexus can't be renamed",
    ),
    (
        "pause <id>",
        "Pause a bot, Nexus included: its schedules and triggers stop",
    ),
    ("resume <id>", "Resume a bot you or an admin paused"),
    ("delete <id> --yes", "Delete a bot; Nexus can't be deleted"),
    ("run <id> [--prompt <text>]", "Wake a bot now, by hand"),
    (
        "logs <id> [--limit <n>]",
        "A bot's recent runs: status, sessions started, spend and outcome",
    ),
    (
        "memory <id> [--search <words>] [--limit <n>]",
        "A bot's memory log, newest first",
    ),
];

pub fn bot_command_names() -> Vec<&'static str> {
    BOT_COMMANDS
        .iter()
        .map(|(name, _)| name.split(' ').next().unwrap_or(""))
        .collect()
}

pub fn bots_help(style: &Style) -> Vec<String> {
    let mut lines = vec![
        format!("{}  nexus bots <command>", style.bold("Usage")),
        String::new(),
        "A bot is an agent that sticks around: a name, a job, its memory and what wakes it. Nexus is the first one."
            .to_string(),
        String::new(),
        style.bold("Commands"),
    ];
    lines.extend(
        BOT_COMMANDS
            .iter()
            .map(|(name, text)| format!("  {}{text}", style.cyan(&pad_end(&format!("bots {name}"), 50)))),
    );
    lines.push(String::new());
    lines.push(
        style.dim(
            "The organization's Bots policy: nexus policy bots [show] | nexus policy bots set (owners and admins).",
        ),
    );
    lines
}

pub fn bots_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let action = args.first().map(String::as_str).unwrap_or("");
    let id = args.get(1).map(String::as_str).filter(|id| !id.is_empty());
    match action {
        "list" => list(cmd),
        "create" => create(cmd),
        "show" | "edit" | "pause" | "resume" | "delete" | "run" | "logs" | "memory" => {
            let Some(id) = id else {
                return usage(
                    format!("Usage: nexus bots {action} <id>"),
                    Some("`nexus bots list` prints your bots' ids."),
                );
            };
            match action {
                "show" => show(id, cmd),
                "edit" => edit(id, cmd),
                "pause" => pause_or_resume(id, true, cmd),
                "resume" => pause_or_resume(id, false, cmd),
                "delete" => delete(id, cmd),
                "run" => run(id, cmd),
                "logs" => logs(id, cmd),
                _ => memory(id, cmd),
            }
        }
        "help" => {
            cmd.lines(bots_help(cmd.style));
            Ok(0)
        }
        "" => usage(
            format!("Usage: nexus bots <{}>", bot_command_names().join("|")),
            Some("Run `nexus bots --help`."),
        ),
        other => usage(
            format!("Unknown command `nexus bots {other}`."),
            Some("Run `nexus bots --help`."),
        ),
    }
}

/// The path of bot `id`, and of one of its routes.
fn bot_path(id: &str, rest: &str) -> String {
    format!("/v1/bots/{}{rest}", enc(id))
}

fn unavailable(status: u16, what: &str) -> Error {
    CliError::hint(
        format!("Bots are not available yet: this Gateway answered {status} to {what}."),
        "The Gateway serves bots only with its NEXUS_BOTS on, and some bot routes are not built yet.",
    )
    .with_code(UNAVAILABLE_CODE)
    .into()
}

fn status_of(error: &Error) -> Option<u16> {
    match error {
        Error::Core(error) => Some(error.status),
        _ => None,
    }
}

/// A call to a bot route, with the refusals in words. 501 is a route not built yet. 404 on `/v1/bots` itself is the
/// switch off; on a bot's route it is a missing bot, a route not built yet or the switch off, which a read of the bot
/// and of the list tells apart.
fn bot_call(result: Result<Value>, id: Option<&str>, what: &str, cmd: &Cmd) -> Result<Value> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    match status_of(&error) {
        Some(501) => return Err(unavailable(501, what)),
        Some(404) => {
            let Some(id) = id else {
                return Err(unavailable(404, what));
            };
            // A route under the bot: when the bot reads, the route is what is missing.
            if !what.ends_with(&bot_path(id, "")) && cmd.core.get(&bot_path(id, "")).is_ok() {
                return Err(unavailable(404, what));
            }
            return match cmd.core.get("/v1/bots") {
                Ok(_) => {
                    Err(CliError::hint(format!("No such bot {id}."), "`nexus bots list` prints your bots' ids.").into())
                }
                Err(probe) => Err(unavailable(status_of(&probe).unwrap_or(404), what)),
            };
        }
        _ => {}
    }
    if let Error::Core(core) = &error
        && core.code.as_deref() == Some("nexus_bot")
    {
        return Err(CliError::hint(
            "Nexus can't be deleted or renamed.",
            "You can pause it: nexus bots pause <id>.",
        )
        .into());
    }
    asked(Err(error))
}

fn list(cmd: &Cmd) -> Result<i32> {
    let answer = bot_call(cmd.core.get("/v1/bots"), None, "GET /v1/bots", cmd)?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    let bots = answer["bots"].as_array().cloned().unwrap_or_default();
    if bots.is_empty() {
        cmd.out("No bots.");
        cmd.out(
            cmd.style
                .dim("Create one: nexus bots create --name \"CI Doctor\" --job \"Keep CI green\""),
        );
        return Ok(0);
    }
    for bot in &bots {
        cmd.out(format!(
            "{}  {}  {}  {}  {}",
            cmd.style.bold(&js_string(bot.get("id"))),
            js_string(bot.get("name")),
            state_of(bot),
            owner_of(bot),
            first_line(s(bot, "job").unwrap_or(""))
        ));
    }
    Ok(0)
}

/// `active`, or `paused` with why.
pub fn state_of(bot: &Value) -> String {
    if bot["paused"] != json!(true) {
        return "active".into();
    }
    match s(bot, "pausedReason") {
        Some(reason) => format!("paused ({reason})"),
        None => "paused".into(),
    }
}

fn owner_of(bot: &Value) -> &'static str {
    match (s(bot, "kind"), s(bot, "ownerKind")) {
        (Some("nexus"), _) => "nexus",
        (_, Some("company")) => "company",
        _ => "personal",
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    if line.chars().count() > 60 {
        format!("{}…", line.chars().take(59).collect::<String>())
    } else {
        line.to_string()
    }
}

fn joined(value: &Value) -> String {
    let items: Vec<&str> = value
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if items.is_empty() {
        "none".into()
    } else {
        items.join(", ")
    }
}

fn show(id: &str, cmd: &Cmd) -> Result<i32> {
    let path = bot_path(id, "");
    let bot = bot_call(cmd.core.get(&path), Some(id), &format!("GET {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&bot));
    }
    let limits = &bot["limits"];
    let mut rows = vec![
        kv("Bot", js_string(bot.get("id"))),
        kv("Name", js_string(bot.get("name"))),
        kv("Owner", owner_of(&bot)),
        kv("Job", js_string(bot.get("job"))),
        kv("Agent", js_string(bot.get("agent"))),
        kv("Model", s(&bot, "model").unwrap_or("the agent's default")),
        kv("Pays with", s(&bot, "pays").unwrap_or("?")),
        kv("Runs on", s(&bot, "runsOn").unwrap_or("?")),
        kv("Projects", joined(&bot["projects"])),
        kv("Skills", joined(&bot["skills"])),
        kv("Connectors", joined(&bot["connectors"])),
        kv("Seen by", s(&bot, "audience").unwrap_or("projects")),
        kv("Trust", s(&bot, "trust").unwrap_or("?")),
        kv(
            "Limits",
            format!(
                "{} runs an hour, {} workers at once",
                js_string(limits.get("runsPerHour")),
                js_string(limits.get("maxWorkers"))
            ),
        ),
        kv("State", state_of(&bot)),
    ];
    if let Some(until) = s(&bot, "resumesAt") {
        rows.push(kv("Resumes", until));
    }
    if let Some(skipped) = bot["skippedCount"].as_u64().filter(|count| *count > 0) {
        rows.push(kv("Skipped", format!("{skipped} events while paused")));
    }
    if let Some(last) = s(&bot, "lastRunAt") {
        rows.push(kv("Last run", last));
    }
    cmd.lines(pairs(cmd.style, &rows));
    Ok(0)
}

fn list_flag(cmd: &Cmd, name: &str) -> Option<Value> {
    cmd.args.flag(name).map(|value| {
        json!(
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
        )
    })
}

fn count_flag(cmd: &Cmd, name: &str) -> Result<Option<u64>> {
    match cmd.args.flag_set(name) {
        None => Ok(None),
        Some(text) => match text.parse::<u64>() {
            Ok(count) => Ok(Some(count)),
            Err(_) => usage(format!("--{name} needs a whole number, not {}.", json!(text)), None),
        },
    }
}

fn trust_flag(cmd: &Cmd, name: &str) -> Result<Option<String>> {
    match cmd.args.flag_set(name) {
        None => Ok(None),
        Some(level) if TRUST_LEVELS.contains(&level) => Ok(Some(level.to_string())),
        Some(level) => usage(
            format!("--{name} is one of {}, not {}.", TRUST_LEVELS.join(", "), json!(level)),
            None,
        ),
    }
}

/// The fields `create` and `edit` share, from their flags.
fn shared_fields(cmd: &Cmd, body: &mut Value) -> Result<()> {
    for (flag, field) in [
        ("projects", "projects"),
        ("skills", "skills"),
        ("connectors", "connectors"),
    ] {
        if let Some(list) = list_flag(cmd, flag) {
            body[field] = list;
        }
    }
    if cmd.has("private") {
        body["audience"] = json!("private");
    } else if let Some(audience) = cmd.args.flag_set("audience") {
        if !matches!(audience, "projects" | "private") {
            return usage("--audience is projects or private.", None);
        }
        body["audience"] = json!(audience);
    }
    if let Some(trust) = trust_flag(cmd, "trust")? {
        body["trust"] = json!(trust);
    }
    Ok(())
}

/// The agent the person's Nexus bot runs, the Gateway's default for a new bot: `--agent` left out copies it.
fn nexus_agent(cmd: &Cmd) -> Result<Option<String>> {
    let answer = bot_call(cmd.core.get("/v1/bots"), None, "GET /v1/bots", cmd)?;
    Ok(answer["bots"]
        .as_array()
        .and_then(|bots| bots.iter().find(|bot| s(bot, "kind") == Some("nexus")))
        .and_then(|bot| s(bot, "agent"))
        .map(str::to_string))
}

fn create(cmd: &Cmd) -> Result<i32> {
    let (Some(name), Some(job)) = (cmd.args.flag_set("name"), cmd.args.flag_set("job")) else {
        return usage(CREATE_USAGE, Some("A bot needs --name and --job."));
    };
    let agent = match cmd.args.flag_set("agent") {
        Some(agent) => agent.to_string(),
        None => match nexus_agent(cmd)? {
            Some(agent) => agent,
            None => {
                return usage(
                    CREATE_USAGE,
                    Some("Your Nexus bot wasn't found to copy its agent from: pass --agent."),
                );
            }
        },
    };
    let owner = cmd.args.flag_set("owner").unwrap_or("person");
    if !matches!(owner, "person" | "company") {
        return usage("--owner is person or company.", Some(CREATE_USAGE));
    }
    let runs_on = cmd.args.flag_set("runs-on").unwrap_or("cloud");
    if !matches!(runs_on, "cloud" | "byoc") {
        return usage("--runs-on is cloud or byoc.", Some(CREATE_USAGE));
    }
    let mut body = json!({ "name": name, "job": job, "ownerKind": owner, "agent": agent, "runsOn": runs_on });
    for (flag, field) in [("model", "model"), ("runner", "runnerId")] {
        if let Some(value) = cmd.args.flag_set(flag) {
            body[field] = json!(value);
        }
    }
    shared_fields(cmd, &mut body)?;
    let (runs, workers) = (count_flag(cmd, "runs-per-hour")?, count_flag(cmd, "max-workers")?);
    if runs.is_some() || workers.is_some() {
        // The defaults the Gateway gives a new bot, for the one left out.
        body["limits"] = json!({ "runsPerHour": runs.unwrap_or(20), "maxWorkers": workers.unwrap_or(2) });
    }
    // The person confirms before a bot exists: bots are permanent and each one costs cloud time.
    if !cmd.has("yes") {
        let whose = if owner == "company" {
            "a company bot, on the company's budget"
        } else {
            "your personal bot, on your plan"
        };
        return usage(
            format!(
                "This creates {}: {whose}, running {agent} on {runs_on}. Its job: {job}",
                json!(name)
            ),
            Some("Bots stay until deleted and each run costs cloud time. Run it again with --yes to create it."),
        );
    }
    let bot = bot_call(cmd.core.post("/v1/bots", body), None, "POST /v1/bots", cmd)?;
    if cmd.json {
        return Ok(cmd.print(&bot));
    }
    cmd.out(format!(
        "{} Created bot {}: {}",
        cmd.style.ok,
        cmd.style.bold(&js_string(bot.get("id"))),
        js_string(bot.get("name"))
    ));
    Ok(0)
}

fn edit(id: &str, cmd: &Cmd) -> Result<i32> {
    let mut body = json!({});
    for (flag, field) in [("name", "name"), ("job", "job"), ("runner", "runnerId")] {
        if let Some(value) = cmd.args.flag_set(flag) {
            body[field] = json!(value);
        }
    }
    if let Some(model) = cmd.args.flag_set("model") {
        body["model"] = if model == "none" { Value::Null } else { json!(model) };
    }
    shared_fields(cmd, &mut body)?;
    let (runs, workers) = (count_flag(cmd, "runs-per-hour")?, count_flag(cmd, "max-workers")?);
    let path = bot_path(id, "");
    let what = format!("PATCH {path}");
    if runs.is_some() || workers.is_some() {
        // A bot's limits change whole: the one left out keeps the bot's.
        let bot = bot_call(cmd.core.get(&path), Some(id), &format!("GET {path}"), cmd)?;
        body["limits"] = json!({
            "runsPerHour": runs.or(bot["limits"]["runsPerHour"].as_u64()).unwrap_or(20),
            "maxWorkers": workers.or(bot["limits"]["maxWorkers"].as_u64()).unwrap_or(2),
        });
        if let Some(spend) = bot["limits"]
            .get("maxSpendPerRunMicros")
            .filter(|spend| !spend.is_null())
        {
            body["limits"]["maxSpendPerRunMicros"] = spend.clone();
        }
    }
    if body.as_object().is_some_and(serde_json::Map::is_empty) {
        return usage(EDIT_USAGE, Some("Say what to change."));
    }
    let bot = bot_call(cmd.core.patch(&path, body), Some(id), &what, cmd)?;
    if cmd.json {
        return Ok(cmd.print(&bot));
    }
    cmd.out(format!("{} Saved {}.", cmd.style.ok, js_string(bot.get("name"))));
    Ok(0)
}

fn pause_or_resume(id: &str, pause: bool, cmd: &Cmd) -> Result<i32> {
    let path = bot_path(id, if pause { "/pause" } else { "/resume" });
    let bot = bot_call(cmd.core.post(&path, json!({})), Some(id), &format!("POST {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&bot));
    }
    let name = js_string(bot.get("name"));
    if pause {
        cmd.out(format!(
            "{} Paused {name}: its schedules and triggers stop.",
            cmd.style.ok
        ));
    } else if bot["paused"] == json!(true) {
        // A pause the system made (a quota, the kill switch) lifts on its own, not by hand.
        cmd.out(format!("{} {name} is still {}.", cmd.style.warn, state_of(&bot)));
        return Ok(1);
    } else {
        cmd.out(format!("{} Resumed {name}.", cmd.style.ok));
    }
    Ok(0)
}

fn delete(id: &str, cmd: &Cmd) -> Result<i32> {
    if !cmd.has("yes") {
        return usage(
            format!("Deleting {id} deletes the bot, its triggers and its memory."),
            Some(&format!("nexus bots delete {id} --yes")),
        );
    }
    let path = bot_path(id, "");
    let answer = bot_call(cmd.core.delete(&path), Some(id), &format!("DELETE {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    cmd.out(format!("{} Deleted {id}.", cmd.style.ok));
    Ok(0)
}

fn run(id: &str, cmd: &Cmd) -> Result<i32> {
    let mut body = json!({});
    if let Some(prompt) = cmd.args.flag_set("prompt") {
        body["prompt"] = json!(prompt);
    }
    let path = bot_path(id, "/runs");
    let run = bot_call(cmd.core.post(&path, body), Some(id), &format!("POST {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&run));
    }
    cmd.out(format!(
        "{} Woke {id}: run {} is {}.",
        cmd.style.ok,
        cmd.style.bold(&js_string(run.get("id"))),
        s(&run, "status").unwrap_or("queued")
    ));
    Ok(0)
}

fn limit_query(cmd: &Cmd) -> Result<Vec<(String, String)>> {
    Ok(count_flag(cmd, "limit")?
        .map(|limit| ("limit".to_string(), limit.to_string()))
        .into_iter()
        .collect())
}

fn with_query(path: String, query: &[(String, String)]) -> String {
    if query.is_empty() {
        return path;
    }
    let pairs: Vec<String> = query
        .iter()
        .map(|(key, value)| format!("{key}={}", enc(value)))
        .collect();
    format!("{path}?{}", pairs.join("&"))
}

fn dollars(micros: u64) -> String {
    format!("${:.2}", micros as f64 / 1_000_000.0)
}

fn logs(id: &str, cmd: &Cmd) -> Result<i32> {
    let path = with_query(bot_path(id, "/runs"), &limit_query(cmd)?);
    let answer = bot_call(cmd.core.get(&path), Some(id), &format!("GET {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    let runs = answer["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        cmd.out(format!("{id} has not run yet."));
        return Ok(0);
    }
    for run in &runs {
        let sessions = run["sessionIds"].as_array().map_or(0, Vec::len);
        let line = format!(
            "{}  {}  {}  {} session{}  {}  {}",
            s(run, "queuedAt").unwrap_or("?"),
            cmd.style.bold(&js_string(run.get("id"))),
            s(run, "status").unwrap_or("?"),
            sessions,
            if sessions == 1 { "" } else { "s" },
            dollars(run["spendMicros"].as_u64().unwrap_or(0)),
            s(run, "outcomeLine").unwrap_or("")
        );
        cmd.out(line.trim_end());
    }
    Ok(0)
}

fn memory(id: &str, cmd: &Cmd) -> Result<i32> {
    let mut query = limit_query(cmd)?;
    if let Some(words) = cmd.args.flag_set("search") {
        query.push(("q".into(), words.into()));
    }
    let path = with_query(bot_path(id, "/memory"), &query);
    let answer = bot_call(cmd.core.get(&path), Some(id), &format!("GET {path}"), cmd)?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    // `BotMemoryView`: the view the bot wakes with, lines word for word and summaries of older seqs.
    let items = answer["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        cmd.out(format!("{id} remembers nothing yet."));
        return Ok(0);
    }
    for item in &items {
        cmd.out(memory_line(item));
    }
    Ok(0)
}

/// One item of a memory view: a line with its seq, time and marks, or a summary of seqs `fromSeq..toSeq`.
pub fn memory_line(item: &Value) -> String {
    if s(item, "kind") == Some("summary") {
        return format!(
            "{}-{}  (summary)  {}",
            js_string(item.get("fromSeq")),
            js_string(item.get("toSeq")),
            js_string(item.get("text"))
        );
    }
    let mut marks = Vec::new();
    if item["pinned"] == json!(true) {
        marks.push("pinned");
    }
    if item["trusted"] == json!(false) {
        marks.push("untrusted");
    }
    let marks = if marks.is_empty() {
        String::new()
    } else {
        format!("  ({})", marks.join(", "))
    };
    format!(
        "{}  {}  {}{marks}",
        js_string(item.get("seq")),
        s(item, "createdAt").unwrap_or("?"),
        js_string(item.get("line"))
    )
}

fn on_off(cmd: &Cmd, name: &str) -> Result<Option<bool>> {
    match cmd.args.flag_set(name) {
        None => Ok(None),
        Some("on") => Ok(Some(true)),
        Some("off") => Ok(Some(false)),
        Some(other) => usage(format!("--{name} is on or off, not {}.", json!(other)), None),
    }
}

/// `nexus policy bots [show]` and `nexus policy bots set`: the organization's Bots policy, or a team's with `--team`.
pub fn policy_bots_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let sub = args.first().map(String::as_str).unwrap_or("show");
    let team = cmd.args.flag_set("team");
    let path = with_query(
        "/v1/policies/bots".to_string(),
        &team
            .map(|team| ("team".to_string(), team.to_string()))
            .into_iter()
            .collect::<Vec<_>>(),
    );
    let answer = match sub {
        "show" => policy_call(cmd.core.get(&path), team, &format!("GET {path}"), cmd)?,
        "set" => {
            let mut body = json!({});
            if let Some(enabled) = on_off(cmd, "enabled")? {
                body["enabled"] = json!(enabled);
            }
            if let Some(cap) = trust_flag(cmd, "trust-cap")? {
                body["trustCap"] = json!(cap);
            }
            if let Some(messaging) = on_off(cmd, "cross-owner-messaging")? {
                body["crossOwnerMessaging"] = json!(messaging);
            }
            if body.as_object().is_some_and(serde_json::Map::is_empty) {
                return usage(POLICY_USAGE, Some("Say what to change."));
            }
            let saved = policy_call(cmd.core.put(&path, body), team, &format!("PUT {path}"), cmd)?;
            if !cmd.json {
                cmd.out(format!("{} Saved the Bots policy.", cmd.style.ok));
            }
            saved
        }
        _ => return usage(POLICY_USAGE, Some("Run `nexus policy help`.")),
    };
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    cmd.lines(policy_lines(cmd.style, &answer));
    Ok(0)
}

fn policy_call(result: Result<Value>, team: Option<&str>, what: &str, cmd: &Cmd) -> Result<Value> {
    match result.as_ref().err().and_then(status_of) {
        Some(501) => Err(unavailable(501, what)),
        // 404 is no such team when the organization's policy reads, else the switch off.
        Some(404) => match team {
            Some(team) if cmd.core.get("/v1/policies/bots").is_ok() => {
                Err(CliError::hint(format!("No such team {team}."), "`nexus team list` prints your teams.").into())
            }
            _ => Err(unavailable(404, what)),
        },
        Some(403) => match result {
            Err(Error::Core(error)) => Err(CliError::hint(
                crate::style::capitalize(&error.message),
                "Only the organization's owners and admins set the Bots policy.",
            )
            .into()),
            other => other,
        },
        _ => asked(result),
    }
}

pub fn policy_lines(style: &Style, policy: &Value) -> Vec<String> {
    let scope = match s(policy, "team") {
        Some(team) => format!("team {team}"),
        None => "the organization".to_string(),
    };
    let yes_no = |field: &str, yes: &str, no: &str| {
        if policy[field] == json!(true) {
            yes.to_string()
        } else {
            no.to_string()
        }
    };
    let mut lines = pairs(
        style,
        &[
            kv("Bots policy", scope),
            kv(
                "Personal bots",
                yes_no("enabled", "on, Nexus included", "off, Nexus included"),
            ),
            kv("Trust cap", s(policy, "trustCap").unwrap_or("?")),
            kv(
                "Across owners",
                yes_no(
                    "crossOwnerMessaging",
                    "bots may message other people's bots and sessions, asking their owner first",
                    "bots message only their owner's bots and sessions",
                ),
            ),
        ],
    );
    if policy["default"] == json!(true) {
        lines.push(style.dim("The default: nobody has chosen."));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_reads_as_active_or_paused_with_why() {
        assert_eq!(state_of(&json!({ "paused": false })), "active");
        assert_eq!(
            state_of(&json!({ "paused": true, "pausedReason": "quota" })),
            "paused (quota)"
        );
        assert_eq!(owner_of(&json!({ "kind": "nexus", "ownerKind": "person" })), "nexus");
        assert_eq!(
            owner_of(&json!({ "kind": "custom", "ownerKind": "company" })),
            "company"
        );
        assert_eq!(first_line("one\ntwo"), "one");
        assert_eq!(first_line(&"x".repeat(80)).chars().count(), 60);
        assert_eq!(dollars(1_250_000), "$1.25");
        assert_eq!(
            with_query("/v1/bots/b/memory".into(), &[("q".into(), "a b".into())]),
            "/v1/bots/b/memory?q=a%20b"
        );
    }
}
