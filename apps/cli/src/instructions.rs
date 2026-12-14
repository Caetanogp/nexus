//! `nexus instructions`: your personal instructions, and a project's, that Nexus gives every cloud agent session it
//! starts for you. Personal instructions go into the agent's own instructions file (`~/.claude/CLAUDE.md`,
//! `~/.codex/AGENTS.md`); a project's go into `CLAUDE.md` and `AGENTS.md` in the folder that holds its
//! repositories. Gateway keeps them (`/v1/agent-instructions`, `/v1/projects/{id}/instructions`).

use serde_json::{Value, json};

use crate::cli::Cmd;
use crate::client::enc;
use crate::error::{CliError, Error, Result, usage};
use crate::json::s;

const SET_USAGE: &str = "Usage: nexus instructions set [--project <id>] (--file <path> | --text <text> | -)";

pub fn instructions_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let action = args.first().map(String::as_str).unwrap_or("show");
    let path = match cmd.args.flag_set("project") {
        Some(project) => format!("/v1/projects/{}/instructions", enc(project)),
        None => nexus_client::agent_instructions::MINE.to_string(),
    };
    match action {
        "show" => show(&path, cmd),
        "set" => {
            let text = match (
                cmd.args.flag_set("file"),
                cmd.args.flag_set("text"),
                args.get(1).map(String::as_str),
            ) {
                (Some(file), None, None) => std::fs::read_to_string(file)
                    .map_err(|error| crate::error::CliError::new(format!("Could not read {file}: {error}")))?,
                (None, Some(text), None) => text.to_string(),
                (None, None, Some("-")) => cmd.ctx.io.read_stdin(),
                _ => {
                    return usage(
                        SET_USAGE,
                        Some("Give one of --file, --text or - (read standard input)."),
                    );
                }
            };
            if text.len() > nexus_client::agent_instructions::MAX_BYTES {
                return usage(
                    format!(
                        "Instructions are at most {} KiB; these are {} bytes.",
                        nexus_client::agent_instructions::MAX_BYTES / 1024,
                        text.len()
                    ),
                    None,
                );
            }
            write(&path, &text, cmd)
        }
        "clear" => write(&path, "", cmd),
        other => usage(
            format!("Unknown command `nexus instructions {other}`."),
            Some("Run `nexus instructions --help`."),
        ),
    }
}

/// A 404 or 405: this Gateway has no instructions routes yet (they answer as an unknown path does), or, for
/// `--project`, the project is not one you are in.
fn not_kept(error: Error, cmd: &Cmd) -> Error {
    match error {
        Error::Core(core) if core.status == 404 || core.status == 405 => {
            let line = if cmd.args.flag_set("project").is_some() {
                "No such project, or this organization's Nexus does not keep project instructions yet."
            } else {
                "Your Nexus account does not keep instructions yet."
            };
            CliError::hint(line, "Ask your administrator to turn them on.").into()
        }
        other => other,
    }
}

fn show(path: &str, cmd: &Cmd) -> Result<i32> {
    let answer = cmd.core.get(path).map_err(|error| not_kept(error, cmd))?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    let text = s(&answer, "text").unwrap_or("");
    if text.is_empty() {
        cmd.out(
            cmd.style
                .dim("No instructions yet. Set them with `nexus instructions set --file <path>`."),
        );
    } else {
        cmd.out(text.trim_end());
    }
    Ok(0)
}

fn write(path: &str, text: &str, cmd: &Cmd) -> Result<i32> {
    let answer: Value = cmd
        .core
        .put(path, json!({ "text": text }))
        .map_err(|error| not_kept(error, cmd))?;
    if cmd.json {
        return Ok(cmd.print(&answer));
    }
    let done = if text.is_empty() { "Cleared" } else { "Saved" };
    let version = answer.get("version").and_then(Value::as_i64).unwrap_or(0);
    cmd.out(format!("{done} (version {version}). New agent sessions get them."));
    Ok(0)
}
