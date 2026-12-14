//! `nexus notices`: the short notices Nexus staff send to people who use the CLI and the desktop app. Anyone reads
//! and dismisses them; Nexus staff also send, withdraw and switch them. The Gateway enforces who may (staff commands
//! answer 403 `staff_required` to everyone else). `--json` prints the Gateway's answer as it is.

use reqwest::Method;
use serde_json::{Map, Value, json};

use crate::Context;
use crate::args::Args;
use crate::cli::cli_client;
use crate::client::{Client, enc};
use crate::client_notices::{dismiss_locally, notices_cache_path, remember_list};
use crate::config::{Config, DEFAULT_URL};
use crate::error::{CliError, Result, usage};
use crate::json::{a, js_string, pretty, s, t};
use crate::style::{Row, Style, ago, col, flex, iso, kv, list, now_ms, pairs, parse_ms};

pub const NOTICE_COMMANDS: &[(&str, &str)] = &[
    (
        "list",
        "The notices that apply to you now (also plain nexus notices): id, severity, title, message, link, dismissed",
    ),
    (
        "dismiss <id>",
        "Stop showing a notice. Signed in, it is dismissed for you on every device; signed out, on this computer only",
    ),
    (
        "send --title T --message M --ends 7d --reason R [--severity info|warning|critical] [--url U] [--surface cli,desktop] [--channel stable,beta,internal] [--from V] [--below V] [--orgs ID,…] [--block] [--starts ISO] [--dry-run]",
        "Nexus staff: send a notice to the CLI, the desktop app or both; --ends is a time such as 7d or 12h, or an ISO time; --dry-run checks it and sends nothing",
    ),
    (
        "history",
        "Nexus staff: the notices sent, newest first, who sent each, and whether notices are switched on",
    ),
    (
        "withdraw <id> --reason R",
        "Nexus staff: end a notice now; every client stops showing it at its next check",
    ),
    (
        "switch [on|off --reason R]",
        "Nexus staff: show whether notices are on; switch every notice off or back on",
    ),
];

pub fn notice_command_names() -> Vec<&'static str> {
    NOTICE_COMMANDS
        .iter()
        .map(|(usage, _)| usage.split(' ').next().unwrap_or(""))
        .collect()
}

/// What the commands share: the run's context, the Gateway and the output.
struct Run<'a> {
    ctx: &'a Context,
    config: &'a Config,
    style: &'a Style,
    args: &'a Args,
    json: bool,
    core_url: String,
}

impl Run<'_> {
    fn out(&self, line: impl AsRef<str>) {
        self.ctx.io.out(line.as_ref());
    }

    fn print(&self, value: &Value) -> i32 {
        self.ctx.io.out(&pretty(value));
        0
    }

    fn key(&self) -> Option<&str> {
        self.config.api_key.as_deref().filter(|key| !key.is_empty())
    }

    /// The Gateway, with the key when there is one.
    fn core(&self) -> Client {
        cli_client(&self.core_url, self.key())
    }

    /// The Gateway for a command that needs a sign-in.
    fn signed_in_core(&self) -> Result<Client> {
        match self.key() {
            Some(key) => Ok(cli_client(&self.core_url, Some(key))),
            None => Err(CliError::hint(
                "You are not logged in.",
                format!("Run `nexus auth login --url {}`.", self.core_url),
            )
            .into()),
        }
    }

    fn flag(&self, name: &str) -> Option<String> {
        self.args.flag_set(name).map(String::from)
    }

    fn cache_path(&self) -> std::path::PathBuf {
        notices_cache_path(&self.ctx.config_path)
    }
}

pub fn notices_command(
    args: &[String],
    ctx: &Context,
    config: &Config,
    style: &Style,
    json: bool,
    flags: &Args,
) -> Result<i32> {
    let run = Run {
        ctx,
        config,
        style,
        args: flags,
        json,
        core_url: if config.url.is_empty() {
            DEFAULT_URL.to_string()
        } else {
            config.url.clone()
        },
    };
    match args.first().map(String::as_str).unwrap_or("list") {
        "list" => list_notices(&run),
        "dismiss" => dismiss(&run, args),
        "send" => send(&run),
        "history" => history(&run),
        "withdraw" => withdraw(&run, args),
        "switch" => switch(&run, args),
        other => usage(
            format!("Unknown command `nexus notices {other}`."),
            Some("Use list, dismiss, send, history, withdraw or switch."),
        ),
    }
}

fn list_notices(run: &Run) -> Result<i32> {
    let answer = run.core().get("/v1/client-notices")?;
    remember_list(&run.cache_path(), &run.core_url, run.key().is_some(), &answer, now_ms());
    if run.json {
        return Ok(run.print(&answer));
    }
    let notices = a(&answer, "notices");
    if answer.get("enabled").and_then(Value::as_bool) == Some(false) || notices.is_empty() {
        run.out("No notices.");
        return Ok(0);
    }
    let style = run.style;
    let rows: Vec<Row> = notices
        .iter()
        .map(|notice| {
            let dismissed = t(notice, "dismissed");
            Row {
                cells: vec![
                    js_string(notice.get("id")),
                    severity_cell(style, s(notice, "severity")),
                    s(notice, "title").unwrap_or_default().to_string(),
                    s(notice, "message").unwrap_or_default().to_string(),
                    s(notice, "url").unwrap_or_default().to_string(),
                    if dismissed { "yes" } else { "no" }.to_string(),
                ],
                muted: dismissed,
                ..Row::default()
            }
        })
        .collect();
    for line in list(
        style,
        &[
            col("Id"),
            col("Severity"),
            col("Title"),
            flex("Message"),
            col("Link"),
            col("Dismissed"),
        ],
        rows,
        None,
    ) {
        run.out(line);
    }
    Ok(0)
}

fn severity_cell(style: &Style, severity: Option<&str>) -> String {
    match severity {
        Some("critical") => style.red("critical"),
        Some("warning") => style.yellow("warning"),
        other => other.unwrap_or("info").to_string(),
    }
}

fn dismiss(run: &Run, args: &[String]) -> Result<i32> {
    let Some(id) = args.get(1) else {
        return usage(
            "Usage: nexus notices dismiss <id>",
            Some("`nexus notices` lists the notices and their ids."),
        );
    };
    let now = now_ms();
    if run.key().is_none() {
        dismiss_locally(&run.cache_path(), &run.core_url, id, now);
        if run.json {
            return Ok(run.print(&json!({ "id": id, "dismissed": true, "scope": "this computer" })));
        }
        run.out(format!(
            "{} Dismissed {id} on this computer only. Sign in with `nexus auth login` to dismiss it everywhere.",
            run.style.ok
        ));
        return Ok(0);
    }
    run.signed_in_core()?
        .call(Method::POST, &format!("/v1/client-notices/{}/dismiss", enc(id)), None)?;
    dismiss_locally(&run.cache_path(), &run.core_url, id, now);
    if run.json {
        return Ok(run.print(&json!({ "id": id, "dismissed": true, "scope": "you" })));
    }
    run.out(format!("{} Dismissed {id}.", run.style.ok));
    Ok(0)
}

/// An end time: a length from now (`30m`, `12h`, `7d`, `2w`) or an ISO time as it is.
fn ends_at(text: &str, now: f64) -> Result<String> {
    let text = text.trim();
    if let Some(unit) = text.chars().last().filter(|c| matches!(c, 'm' | 'h' | 'd' | 'w'))
        && let Ok(count) = text[..text.len() - 1].parse::<u32>()
        && count > 0
    {
        let minutes = match unit {
            'm' => 1.0,
            'h' => 60.0,
            'd' => 24.0 * 60.0,
            _ => 7.0 * 24.0 * 60.0,
        };
        return Ok(iso(now + f64::from(count) * minutes * 60_000.0));
    }
    if parse_ms(text).is_some() {
        return Ok(text.to_string());
    }
    usage(
        format!("`{text}` is not a time."),
        Some("Use a length such as 30m, 12h, 7d or 2w, or an ISO time such as 2026-12-20T12:00:00Z."),
    )
}

fn list_flag(text: &str) -> Value {
    Value::Array(
        text.split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| json!(part))
            .collect(),
    )
}

const SEND_USAGE: &str = "Usage: nexus notices send --title T --message M --ends 7d|ISO --reason R [--severity info|warning|critical] [--url U] [--surface cli,desktop] [--channel stable,beta,internal] [--from V] [--below V] [--orgs ID,…] [--block] [--starts ISO] [--dry-run]";

fn send(run: &Run) -> Result<i32> {
    let (Some(title), Some(message), Some(ends), Some(reason)) = (
        run.flag("title"),
        run.flag("message"),
        run.flag("ends"),
        run.flag("reason"),
    ) else {
        return usage(
            SEND_USAGE,
            Some("--title, --message, --ends and --reason are required. --ends is a time such as 7d or 12h."),
        );
    };
    let severity = run.flag("severity").unwrap_or_else(|| "warning".into());
    if !matches!(severity.as_str(), "info" | "warning" | "critical") {
        return usage(
            format!("`{severity}` is not a severity."),
            Some("Use info, warning or critical."),
        );
    }
    let now = now_ms();
    let mut body = Map::new();
    body.insert("severity".into(), json!(severity));
    body.insert("title".into(), json!(title));
    body.insert("message".into(), json!(message));
    body.insert(
        "surfaces".into(),
        list_flag(&run.flag("surface").unwrap_or_else(|| "cli".into())),
    );
    body.insert("endsAt".into(), json!(ends_at(&ends, now)?));
    body.insert("reason".into(), json!(reason));
    if let Some(url) = run.flag("url") {
        body.insert("url".into(), json!(url));
    }
    if let Some(channel) = run.flag("channel") {
        body.insert("channels".into(), list_flag(&channel));
    }
    if let Some(from) = run.flag("from") {
        body.insert("versionFrom".into(), json!(from));
    }
    if let Some(below) = run.flag("below") {
        body.insert("versionBelow".into(), json!(below));
    }
    if let Some(orgs) = run.flag("orgs") {
        body.insert("orgs".into(), list_flag(&orgs));
    }
    if run.args.has("block") {
        body.insert("blocks".into(), json!(true));
    }
    if let Some(starts) = run.flag("starts") {
        if parse_ms(&starts).is_none() {
            return usage(
                format!("`{starts}` is not a time."),
                Some("--starts takes an ISO time."),
            );
        }
        body.insert("startsAt".into(), json!(starts));
    }
    let dry_run = run.args.has("dry-run");
    if dry_run {
        body.insert("dryRun".into(), json!(true));
    }
    let answer = run
        .signed_in_core()?
        .post("/v1/staff/client-notices", Value::Object(body))?;
    if run.json {
        return Ok(run.print(&answer));
    }
    let notice = answer.get("notice").cloned().unwrap_or(Value::Null);
    if dry_run {
        run.out(format!(
            "{} Dry run: nothing was sent. The Gateway accepts this notice.",
            run.style.ok
        ));
    } else {
        run.out(format!("{} Sent notice {}.", run.style.ok, js_string(notice.get("id"))));
    }
    for line in pairs(run.style, &notice_details(&notice)) {
        run.out(line);
    }
    Ok(0)
}

fn joined(notice: &Value, key: &str) -> String {
    let parts: Vec<&str> = a(notice, key).iter().filter_map(Value::as_str).collect();
    if parts.is_empty() {
        "all".into()
    } else {
        parts.join(", ")
    }
}

fn notice_details(notice: &Value) -> Vec<(String, String)> {
    let mut details = vec![
        kv("Id", js_string(notice.get("id"))),
        kv("Severity", s(notice, "severity").unwrap_or_default()),
        kv("Title", s(notice, "title").unwrap_or_default()),
        kv("Message", s(notice, "message").unwrap_or_default()),
    ];
    if let Some(url) = s(notice, "url") {
        details.push(kv("Link", url));
    }
    details.push(kv("Surfaces", joined(notice, "surfaces")));
    details.push(kv("Channels", joined(notice, "channels")));
    for (label, key) in [("From", "versionFrom"), ("Below", "versionBelow")] {
        if let Some(version) = s(notice, key) {
            details.push(kv(label, version));
        }
    }
    if !a(notice, "orgs").is_empty() {
        details.push(kv("Orgs", joined(notice, "orgs")));
    }
    if t(notice, "blocks") {
        details.push(kv("Blocks", "yes: covered versions are refused until they update"));
    }
    details.push(kv("Starts", s(notice, "startsAt").unwrap_or_default()));
    details.push(kv("Ends", s(notice, "endsAt").unwrap_or_default()));
    details
}

fn history(run: &Run) -> Result<i32> {
    let answer = run.signed_in_core()?.get("/v1/staff/client-notices")?;
    if run.json {
        return Ok(run.print(&answer));
    }
    let style = run.style;
    let notices = a(&answer, "notices");
    if notices.is_empty() {
        run.out("No notices sent.");
    } else {
        let rows: Vec<Row> = notices
            .iter()
            .map(|notice| {
                let withdrawn = s(notice, "withdrawnAt").is_some();
                Row {
                    cells: vec![
                        js_string(notice.get("id")),
                        severity_cell(style, s(notice, "severity")),
                        a(notice, "surfaces")
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(","),
                        s(notice, "title").unwrap_or_default().to_string(),
                        s(notice, "createdByEmail").unwrap_or_default().to_string(),
                        ago(s(notice, "createdAt").unwrap_or_default()),
                        if withdrawn { "withdrawn" } else { "live" }.to_string(),
                        notice
                            .get("dismissals")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            .to_string(),
                    ],
                    muted: withdrawn,
                    ..Row::default()
                }
            })
            .collect();
        for line in list(
            style,
            &[
                col("Id"),
                col("Severity"),
                col("Surfaces"),
                flex("Title"),
                col("Sent by"),
                col("When"),
                col("State"),
                col("Dismissals"),
            ],
            rows,
            None,
        ) {
            run.out(line);
        }
    }
    if let Some(switch) = answer.get("switch").filter(|switch| switch.is_object()) {
        run.out("");
        run.out(switch_line(style, switch));
    }
    Ok(0)
}

fn switch_line(style: &Style, switch: &Value) -> String {
    if switch.get("enabled").and_then(Value::as_bool) == Some(false) {
        let mut line = style.red("Notices are off.");
        if let Some(reason) = s(switch, "reason").filter(|reason| !reason.is_empty()) {
            line.push_str(&format!(" {reason}"));
        }
        if let Some(who) = s(switch, "setByEmail") {
            line.push_str(&format!(" Set by {who}."));
        }
        line
    } else {
        "Notices are on.".to_string()
    }
}

fn withdraw(run: &Run, args: &[String]) -> Result<i32> {
    let (Some(id), Some(reason)) = (args.get(1), run.flag("reason")) else {
        return usage(
            "Usage: nexus notices withdraw <id> --reason R",
            Some("`nexus notices history` lists the notices and their ids."),
        );
    };
    let answer = run.signed_in_core()?.post(
        &format!("/v1/staff/client-notices/{}/withdraw", enc(id)),
        json!({ "reason": reason }),
    )?;
    if run.json {
        return Ok(run.print(&answer));
    }
    run.out(format!("{} Withdrew notice {id}.", run.style.ok));
    Ok(0)
}

fn switch(run: &Run, args: &[String]) -> Result<i32> {
    let core = run.signed_in_core()?;
    let path = "/v1/staff/client-notices/switch";
    let state = match args.get(1).map(String::as_str) {
        None => {
            let answer = core.get(path)?;
            return show_switch(run, &answer);
        }
        Some("on") => true,
        Some("off") => false,
        Some(other) => {
            return usage(
                format!("`{other}` is not a switch state."),
                Some("Use `nexus notices switch`, `switch on --reason R` or `switch off --reason R`."),
            );
        }
    };
    let Some(reason) = run.flag("reason") else {
        return usage(
            format!(
                "Usage: nexus notices switch {} --reason R",
                if state { "on" } else { "off" }
            ),
            Some("The reason goes in the record."),
        );
    };
    let answer = core.put(path, json!({ "enabled": state, "reason": reason }))?;
    show_switch(run, &answer)
}

fn show_switch(run: &Run, answer: &Value) -> Result<i32> {
    if run.json {
        return Ok(run.print(answer));
    }
    run.out(switch_line(run.style, answer));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_becomes_an_iso_time() {
        let now = parse_ms("2026-12-08T12:00:00Z").expect("time");
        assert_eq!(ends_at("7d", now).expect("7d"), "2026-12-15T12:00:00.000Z");
        assert_eq!(ends_at("12h", now).expect("12h"), "2026-12-09T00:00:00.000Z");
        assert_eq!(ends_at("30m", now).expect("30m"), "2026-12-08T12:30:00.000Z");
        assert_eq!(ends_at("1w", now).expect("1w"), "2026-12-15T12:00:00.000Z");
        assert_eq!(
            ends_at("2026-12-20T00:00:00Z", now).expect("iso"),
            "2026-12-20T00:00:00Z"
        );
        assert!(ends_at("soon", now).is_err());
        assert!(ends_at("0d", now).is_err());
    }

    #[test]
    fn lists_split_on_commas() {
        assert_eq!(list_flag("cli, desktop,"), json!(["cli", "desktop"]));
    }
}
