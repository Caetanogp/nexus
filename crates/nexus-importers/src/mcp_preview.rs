//! Inspect a complete MCP configuration without reading credentials or launching servers.

mod input;
pub mod proposal;
mod validate;
use validate::{validate_command, validate_url, variable};

use crate::{McpDraft, files, mcp};
use input::Entry;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    ClaudeOrCursor,
    Codex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    InvalidConfig,
    InvalidName,
    UnsupportedTransport,
    ConflictingFields,
    InvalidCommand,
    InvalidUrl,
    PossibleSecret,
    UnsupportedReference,
    InvalidCredentialName,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "The configuration exceeds the import size limit.",
            Self::InvalidConfig => "Check the configuration syntax, duplicate keys and unsupported fields.",
            Self::InvalidName => "Give each server a unique name with letters, digits, hyphens or underscores.",
            Self::UnsupportedTransport => "Only stdio and HTTP servers are supported. SSE is unavailable.",
            Self::ConflictingFields => "Use command and env for stdio or URL and headers for HTTP.",
            Self::InvalidCommand => "Check the command and its arguments for empty commands or control characters.",
            Self::InvalidUrl => "Use an absolute HTTP or HTTPS URL.",
            Self::UnsupportedReference => "Nexus cannot expand variable references in commands, arguments or URLs.",
            Self::PossibleSecret => "Remove credentials from commands, arguments and URLs before importing.",
            Self::InvalidCredentialName => {
                "Check environment variable and header names for invalid characters or duplicates."
            }
        })
    }
}

impl std::error::Error for Error {}

pub(super) enum Transport {
    Stdio,
    Http,
}

pub(super) fn transport(kind: Option<&str>, command: bool, url: bool) -> Result<Transport, Error> {
    match (kind, command, url) {
        (None | Some("stdio"), true, false) => Ok(Transport::Stdio),
        (None | Some("http"), false, true) => Ok(Transport::Http),
        (None | Some("stdio" | "http"), _, _) => Err(Error::ConflictingFields),
        _ => Err(Error::UnsupportedTransport),
    }
}

/// Preview all servers or return a diagnostic that contains no source text.
/// A successful preview grants no permission to run a command.
pub fn parse(format: Format, text: &str) -> Result<Vec<McpDraft>, Error> {
    if text.len() as u64 > files::MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let servers = match format {
        Format::ClaudeOrCursor => {
            // Serde also accepts a positional array for a struct.
            if !text.trim_start().starts_with('{') {
                return Err(Error::InvalidConfig);
            }
            serde_json::from_str::<input::Json>(text)
                .map_err(|_| Error::InvalidConfig)?
                .servers
        }
        Format::Codex => {
            toml::from_str::<input::Toml>(text)
                .map_err(|_| Error::InvalidConfig)?
                .servers
        }
    };
    if servers.is_empty() {
        return Err(Error::InvalidConfig);
    }
    let mut seen = HashSet::new();
    servers
        .into_iter()
        .map(|(name, entry)| {
            if mcp::server_name(&name).as_ref() != Some(&name) || !seen.insert(name.to_ascii_lowercase()) {
                return Err(Error::InvalidName);
            }
            draft(format, name, entry)
        })
        .collect()
}

fn draft(format: Format, name: String, entry: Entry) -> Result<McpDraft, Error> {
    let mode = transport(entry.kind.as_deref(), entry.command.is_some(), entry.url.is_some())?;
    let codex_headers =
        entry.http_headers.is_some() || entry.env_http_headers.is_some() || entry.bearer_token_env_var.is_some();
    let mut draft = McpDraft {
        name,
        ..Default::default()
    };
    match mode {
        Transport::Stdio => {
            if entry.headers.is_some() || codex_headers {
                return Err(Error::ConflictingFields);
            }
            let command = entry.command.ok_or(Error::InvalidCommand)?;
            draft.args = entry.args.unwrap_or_default();
            validate_command(&command, &draft.args)?;
            draft.command = Some(command);
            draft.secrets = entry.env.unwrap_or_default();
            if !draft.secrets.iter().all(|name| variable(name)) {
                return Err(Error::InvalidCredentialName);
            }
        }
        Transport::Http => {
            if entry.env.is_some()
                || entry.args.is_some()
                || (format == Format::ClaudeOrCursor && codex_headers)
                || (format == Format::Codex && entry.headers.is_some())
            {
                return Err(Error::ConflictingFields);
            }
            let url = entry.url.ok_or(Error::InvalidUrl)?;
            validate_url(&url)?;
            draft.url = Some(url);
            draft.secrets = entry.headers.or(entry.http_headers).unwrap_or_default();
            draft.secrets.extend(entry.env_http_headers.unwrap_or_default());
            if let Some(var) = entry.bearer_token_env_var {
                if !variable(&var) {
                    return Err(Error::InvalidCredentialName);
                }
                draft.secrets.push("Authorization".into());
            }
            validate_header_names(&draft.secrets)?;
        }
    }
    Ok(draft)
}

fn validate_header_names(names: &[String]) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for name in names {
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || !seen.insert(name.to_ascii_lowercase())
        {
            return Err(Error::InvalidCredentialName);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "mcp_preview_tests.rs"]
mod tests;
