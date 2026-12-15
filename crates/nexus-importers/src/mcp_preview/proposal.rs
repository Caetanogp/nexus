//! A single server proposal containing credential names only.

use std::collections::HashSet;

use serde::Deserialize;

use super::{Error, validate_command, validate_header_names, validate_url, variable};
use crate::{files, mcp};

/// The validated transport and its declared credential names.
#[derive(PartialEq, Eq)]
pub enum Endpoint {
    Stdio {
        command: String,
        args: Vec<String>,
        env_names: Vec<String>,
    },
    Http {
        url: String,
        header_names: Vec<String>,
    },
}

/// A proposal checked by the same command and URL rules as setup import.
#[derive(PartialEq, Eq)]
pub struct Proposal {
    name: String,
    endpoint: Endpoint,
}

impl Proposal {
    pub fn into_parts(self) -> (String, Endpoint) {
        (self.name, self.endpoint)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Input {
    Stdio {
        name: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env_names: Vec<String>,
    },
    Http {
        name: String,
        url: String,
        #[serde(default)]
        header_names: Vec<String>,
    },
}

/// Read one JSON object directly so duplicate fields cannot disappear into a map.
/// Error text contains no source values.
pub fn parse(text: &str) -> Result<Proposal, Error> {
    if text.len() as u64 > files::MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let input: Input = serde_json::from_str(text).map_err(|_| Error::InvalidConfig)?;
    let (name, endpoint) = match input {
        Input::Stdio {
            name,
            command,
            args,
            env_names,
        } => {
            validate_proposed_command(&command, &args)?;
            let mut seen = HashSet::new();
            if !env_names.iter().all(|name| variable(name) && seen.insert(name)) {
                return Err(Error::InvalidCredentialName);
            }
            (
                name,
                Endpoint::Stdio {
                    command,
                    args,
                    env_names,
                },
            )
        }
        Input::Http {
            name,
            url,
            header_names,
        } => {
            validate_url(&url)?;
            // A proposal has no way to distinguish a URL query value from a credential.
            if url.contains('?') {
                return Err(Error::PossibleSecret);
            }
            validate_header_names(&header_names)?;
            (name, Endpoint::Http { url, header_names })
        }
    };
    if mcp::server_name(&name).as_ref() != Some(&name) || mcp::looks_secret(&name) {
        return Err(Error::InvalidName);
    }
    Ok(Proposal { name, endpoint })
}

fn validate_proposed_command(command: &str, args: &[String]) -> Result<(), Error> {
    validate_command(command, args)?;
    let drive_prefix = matches!(command.as_bytes(), [first, b':', ..] if first.is_ascii_alphabetic());
    if (command.contains(['/', '\\']) || drive_prefix) && !std::path::Path::new(command).is_absolute() {
        return Err(Error::InvalidCommand);
    }
    for word in std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .flat_map(str::split_whitespace)
    {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let option = name.to_ascii_lowercase();
        if matches!(
            option.as_str(),
            "--header"
                | "--http-header"
                | "--user"
                | "--username"
                | "--login"
                | "--login-options"
                | "--proxy-user"
                | "--http-user"
                | "--ftp-user"
                | "--auth-user"
                | "--proxy-username"
                | "--userpwd"
                | "--proxy-userpwd"
                | "--userpass"
                | "--user-password"
                | "--login-password"
                | "--pass"
                | "--passwd"
                | "--pwd"
                | "--password-file"
                | "--netrc"
                | "--netrc-file"
                | "--netrc-optional"
        ) || ambiguous_short_option(command, name, word.contains('='))
            || (!value.is_empty() && variable(name))
            || (word.contains("://") && word.contains('?'))
        {
            return Err(Error::PossibleSecret);
        }
    }
    Ok(())
}

// A sub-option can take its argument from the rest of the token or the next
// argv entry. Only accept recognized bundles of argument-free switches.
fn ambiguous_short_option(command: &str, name: &str, attached: bool) -> bool {
    let Some(short) = name.strip_prefix('-').filter(|name| !name.starts_with('-')) else {
        return false;
    };
    if attached || matches!(short, "H" | "u" | "U" | "b" | "E") {
        return true;
    }
    if short.len() <= 1 || short.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let executable = std::path::Path::new(command)
        .file_name()
        .and_then(std::ffi::OsStr::to_str);
    !(matches!(executable, Some("curl" | "curl.exe")) && short.bytes().all(|switch| b"fsSLvq".contains(&switch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_exact_argv_and_credential_names() {
        let (name, endpoint) = parse(
            r#"{"type":"stdio","name":"local-docs","command":"local docs","args":["a b",""],"env_names":["DOCS_TOKEN"]}"#,
        )
        .expect("valid proposal")
        .into_parts();
        assert_eq!(name, "local-docs");
        assert!(matches!(endpoint, Endpoint::Stdio { command, args, env_names }
            if command == "local docs" && args == ["a b", ""] && env_names == ["DOCS_TOKEN"]));
        let (_, endpoint) =
            parse(r#"{"type":"http","name":"docs","url":"https://example.com/mcp","header_names":["Authorization"]}"#)
                .expect("valid proposal")
                .into_parts();
        assert!(matches!(endpoint, Endpoint::Http { url, header_names }
            if url == "https://example.com/mcp" && header_names == ["Authorization"]));
    }

    #[test]
    fn accepts_only_bare_or_platform_absolute_executables() {
        for command in ["bin/docs", "./docs", "bin\\docs", "C:docs", "C:bin\\docs"] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command});
            assert!(matches!(parse(&input.to_string()), Err(Error::InvalidCommand)));
        }
        let absolute = if cfg!(windows) {
            r"C:\Tools\docs.exe"
        } else {
            "/opt/docs"
        };
        for command in ["docs", absolute] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": ["--root", "my project"]});
            assert!(parse(&input.to_string()).is_ok());
        }
    }

    #[test]
    fn accepts_common_noncredential_options() {
        for input in [
            r#"{"type":"stdio","name":"docs","command":"curl","args":["-fsSL","https://example.com/mcp"]}"#,
            r#"{"type":"stdio","name":"docs","command":"npx","args":["-y","docs"]}"#,
        ] {
            assert!(parse(input).is_ok());
        }
    }

    #[test]
    fn refuses_conflicts_duplicates_and_credentials_without_echoing_input() {
        for input in [
            r#"{"type":"stdio","name":"docs","command":"docs","command":"private-value"}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","url":"https://example.com/private-value"}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","env":{"DOCS_TOKEN":"private-value"}}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","env_names":["DOCS_TOKEN=private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["--token","private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["--user","alice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["--user=alice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["-u","alice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["-ualice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["-Ualice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"curl","args":["-su","alice:private-value","https://example.com/mcp"]}"#,
            r#"{"type":"stdio","name":"docs","command":"curl","args":["-sualice:private-value","https://example.com/mcp"]}"#,
            r#"{"type":"stdio","name":"docs","command":"curl","args":["-fsS=private-value","https://example.com/mcp"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["--proxy-user","alice:private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["-H","X-Custom: private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"env","args":["CUSTOM=private-value","docs"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["--url=https://example.com/api?custom=private-value"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","args":["${DOCS_TOKEN}"]}"#,
            r#"{"type":"stdio","name":"docs","command":"docs","env_names":["DOCS_TOKEN","DOCS_TOKEN"]}"#,
            r#"{"type":"http","name":"docs","url":"https://example.com/mcp","headers":{"Authorization":"private-value"}}"#,
            r#"{"type":"http","name":"docs","url":"https://private-value@example.com/mcp"}"#,
            r#"{"type":"http","name":"docs","url":"https://example.com/mcp?name=private-value"}"#,
            r#"{"type":"http","name":"docs","url":"https://example.com/mcp","header_names":["Authorization","authorization"]}"#,
            r#"{"type":"sse","name":"docs","url":"https://example.com/mcp"}"#,
            r#"[{"type":"stdio","name":"docs","command":"docs"}]"#,
        ] {
            let error = parse(input).err().expect("input must be refused");
            assert!(!error.to_string().contains("private-value"));
        }
    }
}
