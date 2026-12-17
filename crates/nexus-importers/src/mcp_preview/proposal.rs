//! A single server proposal containing credential names only.
//!
//! Use explicit argv. Inline evaluation and wrapper forms that hide argv are unsupported.
//! The interpreter exceptions cover direct commands, plain `env`, and plain `uv run`.
//! Docker environment options take names before the image, in a recognized launch prefix.
//! Validation examines the submitted text. Executable and script contents are outside its scope.

use std::{collections::HashSet, ops::Range};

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
    let (program, first_option) = effective_program(command, args);
    let docker = DockerLaunch::parse(&program, args, first_option);
    validate_wrappers(command, args, &docker)?;
    let curl = if program == "curl" {
        Some(first_option - 1)
    } else {
        // A launcher may name curl by executable or by Docker image.
        args.iter()
            .enumerate()
            .find(|(index, arg)| !docker.is_option(index + 1) && docker.program_at(index + 1, arg) == "curl")
            .map(|(index, _)| index + 1)
    };
    let (wrapper, curl_args) = args.split_at(curl.unwrap_or(args.len()));
    if curl.is_some() {
        validate_curl_args(curl_args)?;
    }
    for (index, word) in std::iter::once(command)
        .chain(wrapper.iter().map(String::as_str))
        .enumerate()
        .flat_map(|(index, arg)| arg.split_whitespace().map(move |word| (index, word)))
    {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let option = name.to_ascii_lowercase();
        let interpreter_switch = index == first_option
            && wrapper.get(index - 1).is_some_and(|arg| arg == word)
            && interpreter_switch(&program, word);
        // The parser already checked every flag and variable name in this range.
        if docker.is_option(index) {
            continue;
        }
        if matches!(
            option.as_str(),
            "--header"
                | "--http-header"
                | "--eval"
                | "--print"
                | "--user"
                | "--username"
                | "--login"
                | "--login-options"
                | "--proxy-user"
                | "--cert"
                | "--proxy-cert"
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
        ) || (docker.is_docker() && option == "--env")
            || (!interpreter_switch && ambiguous_short_option(name, word.contains('=')))
            || (!value.is_empty() && variable(name))
            || (word.contains("://") && word.contains('?'))
        {
            return Err(Error::PossibleSecret);
        }
    }
    Ok(())
}

fn executable(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    match name.strip_suffix(".exe") {
        Some(name) => name.into(),
        None => name,
    }
}

// Resolve the simple forms of env and uv run. Other wrapper options do not
// establish the interpreter position and cannot enable the short switches.
fn effective_program(command: &str, args: &[String]) -> (String, usize) {
    let mut program = executable(command);
    let mut tail = args;
    loop {
        let rest = match (program.as_str(), tail) {
            ("env", rest) => rest,
            ("uv", [verb, rest @ ..]) if verb == "run" => rest,
            _ => break,
        };
        let rest = match rest {
            [separator, rest @ ..] if separator == "--" => rest,
            _ => rest,
        };
        let Some((next, rest)) = rest.split_first() else { break };
        if next.starts_with('-') || next.contains('=') {
            break;
        }
        program = executable(next);
        tail = rest;
    }
    (program, args.len() - tail.len() + 1)
}

enum DockerLaunch {
    Other,
    UnknownPrefix,
    // Indices count the executable at zero. The options end at the image.
    Run { options: Range<usize> },
}

impl DockerLaunch {
    fn parse(program: &str, args: &[String], first_option: usize) -> Self {
        if program != "docker" {
            return Self::Other;
        }
        if args.get(first_option - 1).is_none_or(|arg| arg != "run") {
            return Self::UnknownPrefix;
        }
        let Some(count) = docker_option_count(&args[first_option..]) else {
            return Self::UnknownPrefix;
        };
        let start = first_option + 1;
        Self::Run {
            options: start..start + count,
        }
    }

    fn is_docker(&self) -> bool {
        !matches!(self, Self::Other)
    }

    fn is_option(&self, index: usize) -> bool {
        matches!(self, Self::Run { options } if options.contains(&index))
    }

    fn program_at(&self, index: usize, word: &str) -> String {
        let image = match self {
            Self::Other => false,
            Self::Run { options } => index == options.end,
            // An unfamiliar option grants no exemptions. Keep checking for image names.
            Self::UnknownPrefix => index != 0,
        };
        if image { image_program(word) } else { executable(word) }
    }
}

// Only this launch prefix establishes whether an environment option belongs to
// Docker. Treat unfamiliar options like ordinary argv, with no flag exceptions.
fn docker_option_count(args: &[String]) -> Option<usize> {
    let mut args = args.iter().enumerate();
    while let Some((index, arg)) = args.next() {
        match arg.as_str() {
            "--rm" | "-i" | "--interactive" | "-t" | "--tty" => {}
            "-e" | "--env" => {
                args.next().filter(|(_, name)| variable(name))?;
            }
            "--" => {
                return args
                    .next()
                    .filter(|(_, image)| image_operand(image))
                    .map(|(index, _)| index);
            }
            arg if arg.strip_prefix("--env=").is_some_and(variable) => {}
            image if image_operand(image) => return Some(index),
            _ => return None,
        }
    }
    None
}

fn image_operand(word: &str) -> bool {
    !word.is_empty() && !word.starts_with('-') && !word.contains(char::is_whitespace)
}

fn image_program(word: &str) -> String {
    let image = word.rsplit('/').next().unwrap_or_default();
    executable(image.split([':', '@']).next().unwrap_or_default())
}

fn validate_wrappers(command: &str, args: &[String], docker: &DockerLaunch) -> Result<(), Error> {
    let mut env = false;
    for (index, word) in std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .enumerate()
    {
        if docker.is_option(index) {
            continue;
        }
        let program = docker.program_at(index, word);
        let tail = &args[index..];
        env |= program == "env";
        if matches!(program.as_str(), "pwsh" | "powershell" | "cmd")
            || (matches!(program.as_str(), "sh" | "bash" | "dash" | "zsh" | "fish")
                && tail.first().is_none_or(|next| next.starts_with('-')))
            || (program == "deno" && tail.iter().any(|arg| arg == "eval"))
            || (python(&program) && tail.iter().any(|arg| arg.starts_with("-c")))
        {
            return Err(Error::PossibleSecret);
        }
    }
    // Inline wrapper programs can hide options from the argv checks. A Docker
    // entrypoint override also changes which executable reads argv.
    if args.iter().any(|arg| {
        let option = arg.split_once('=').map_or(arg.as_str(), |(option, _)| option);
        matches!(option, "--call" | "--entrypoint") || (env && matches!(option, "-S" | "--split-string"))
    }) {
        return Err(Error::PossibleSecret);
    }
    Ok(())
}

fn python(program: &str) -> bool {
    program.strip_prefix("python").is_some_and(|version| {
        version.is_empty()
            || version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn interpreter_switch(program: &str, word: &str) -> bool {
    (word == "-jar" && program == "java") || (word == "-u" && python(program))
}

// A short option can take the next argv entry as its value.
fn ambiguous_short_option(name: &str, attached: bool) -> bool {
    let Some(short) = name.strip_prefix('-').filter(|name| !name.starts_with('-')) else {
        return false;
    };
    attached
        || matches!(short, "H" | "u" | "U" | "b" | "e" | "E" | "p" | "k" | "c")
        || (short.len() > 1 && !short.bytes().all(|byte| byte.is_ascii_digit()))
}

fn validate_curl_args(args: &[String]) -> Result<(), Error> {
    let mut args = args.iter();
    let mut positional = false;
    while let Some(arg) = args.next() {
        if positional || !arg.starts_with('-') {
            curl_url(arg)?;
            continue;
        }
        if arg == "--" {
            positional = true;
            continue;
        }
        let (option, attached) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        match option {
            "--url" => curl_url(
                attached
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or(Error::PossibleSecret)?,
            )?,
            "--connect-timeout" | "--max-time" | "--retry-delay" | "--retry-max-time" | "--retry" => {
                let value = attached
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or(Error::PossibleSecret)?;
                let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
                if whole.is_empty() || !whole.bytes().chain(fraction.bytes()).all(|byte| byte.is_ascii_digit()) {
                    return Err(Error::PossibleSecret);
                }
            }
            "-X" | "--request" => {
                let value = attached
                    .or_else(|| args.next().map(String::as_str))
                    .ok_or(Error::PossibleSecret)?;
                if !matches!(value, "GET" | "HEAD" | "OPTIONS" | "POST" | "DELETE" | "PUT" | "PATCH") {
                    return Err(Error::PossibleSecret);
                }
            }
            "--fail"
            | "--fail-with-body"
            | "--silent"
            | "--show-error"
            | "--location"
            | "--no-progress-meter"
            | "--http1.1"
            | "--http2"
            | "--disable"
            | "--head"
            | "--compressed"
                if attached.is_none() => {}
            _ if attached.is_none()
                && option.strip_prefix('-').is_some_and(|short| {
                    !short.is_empty() && short.bytes().all(|switch| b"fsSLvqI".contains(&switch))
                }) => {}
            _ => return Err(Error::PossibleSecret),
        }
    }
    Ok(())
}

fn curl_url(value: &str) -> Result<(), Error> {
    validate_url(value)?;
    if value.contains('?') {
        return Err(Error::PossibleSecret);
    }
    Ok(())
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
    fn checks_curl_options_through_common_wrappers() {
        for (command, prefix) in [
            ("curl", vec![]),
            ("CURL.EXE", vec![]),
            ("env", vec!["curl"]),
            ("busybox", vec!["curl"]),
            ("docker", vec!["run", "curlimages/curl"]),
            ("docker", vec!["run", "curlimages/curl:8.10.1"]),
            ("docker", vec!["run", "curlimages/curl@sha256:abcd"]),
        ] {
            for option in ["--cert", "--proxy-cert", "--config", "--oauth2-bearer"] {
                let attached = format!("{option}=client.pem:private-value");
                for options in [vec![option, "client.pem:private-value"], vec![attached.as_str()]] {
                    let input = serde_json::json!({
                        "type": "stdio", "name": "docs", "command": command,
                        "args": prefix.iter().copied().chain(options).chain(["https://example.com/mcp"]).collect::<Vec<_>>(),
                    });
                    let Err(error) = parse(&input.to_string()) else {
                        panic!("credential option accepted: {option}")
                    };
                    assert!(!error.to_string().contains("private-value"));
                }
            }
            let input = serde_json::json!({
                "type": "stdio", "name": "docs", "command": command,
                "args": prefix.into_iter().chain(["-qfsS", "--max-time=5", "--url", "https://example.com/mcp"]).collect::<Vec<_>>(),
            });
            assert!(parse(&input.to_string()).is_ok(), "{command}");
        }
    }

    #[test]
    fn refuses_wrappers_that_hide_the_effective_arguments() {
        for (command, args) in [
            ("env", ["-S", "curl --cert client.pem:private-value"]),
            ("sh", ["-c", "curl --cert client.pem:private-value"]),
            ("npm", ["--call", "curl --cert client.pem:private-value"]),
            ("docker", ["--entrypoint=curl", "--cert=client.pem:private-value"]),
        ] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
            assert!(matches!(parse(&input.to_string()), Err(Error::PossibleSecret)));
        }
    }

    #[test]
    fn rejects_certificates_and_inline_evaluation_through_wrappers() {
        for (command, args) in [
            (
                "docker",
                vec![
                    "run",
                    "curlimages/curl:8.10.1",
                    "--cert",
                    "client.pem:private-value",
                    "https://example.com/mcp",
                ],
            ),
            (
                "docker",
                vec![
                    "run",
                    "curlimages/curl@sha256:abcd",
                    "--proxy-cert=client.pem:private-value",
                    "https://example.com/mcp",
                ],
            ),
            ("docs", vec!["--cert=client.pem:private-value"]),
            ("env", vec!["node", "--eval=private-value"]),
            ("node", vec!["-e", "private-value"]),
            ("ruby", vec!["-e", "private-value"]),
            ("perl", vec!["-e", "private-value"]),
            ("deno", vec!["eval", "private-value"]),
            ("deno", vec!["--quiet", "eval", "private-value"]),
        ] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
            let Err(error) = parse(&input.to_string()) else {
                panic!("unsafe argv accepted for {command}")
            };
            assert!(matches!(error, Error::PossibleSecret));
            assert!(!error.to_string().contains("private-value"));
        }
    }

    #[test]
    fn treats_only_pre_image_docker_environment_options_as_names() {
        for (image, options) in [
            ("node:22", vec!["-e", "inline_literal"]),
            ("node:22", vec!["-p", "inline_literal"]),
            ("node:22", vec!["--print", "inline_literal"]),
            (
                "registry.example:5000/team/node@sha256:abcd",
                vec!["--eval=inline_literal"],
            ),
            ("registry.example:5000/team/server:2", vec!["-e", "inline_literal"]),
            ("node:22", vec!["--env", "DOCS_TOKEN"]),
            ("deno:2", vec!["eval", "inline_literal"]),
        ] {
            let args = ["run", "-e", "DOCS_TOKEN", image]
                .into_iter()
                .chain(options)
                .collect::<Vec<_>>();
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": "docker", "args": args});
            let Err(error) = parse(&input.to_string()) else {
                panic!("unsafe argv accepted for {image}")
            };
            assert!(matches!(error, Error::PossibleSecret));
            assert!(!error.to_string().contains("inline_literal"));
        }
        for prefix in [vec!["--context", "local", "run"], vec!["container", "run"]] {
            let args = prefix
                .into_iter()
                .chain(["node:22", "-e", "inline_literal"])
                .collect::<Vec<_>>();
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": "docker", "args": args});
            assert!(matches!(parse(&input.to_string()), Err(Error::PossibleSecret)));
        }
        for image in ["node:22", "registry.example:5000/team/node@sha256:abcd"] {
            let input = serde_json::json!({
                "type": "stdio", "name": "docs", "command": "docker",
                "args": ["run", "--rm", "-i", "-e", "DOCS_TOKEN", "--env", "curl", "--env=OTHER_TOKEN", image, "server.js"],
            });
            assert!(parse(&input.to_string()).is_ok(), "{image}");
        }
        let assigned = serde_json::json!({
            "type": "stdio", "name": "docs", "command": "docker",
            "args": ["run", "-e", "DOCS_TOKEN=inline_literal", "node:22"],
        });
        assert!(matches!(parse(&assigned.to_string()), Err(Error::PossibleSecret)));
    }

    #[test]
    fn rejects_inline_switches_when_the_launcher_is_unresolved() {
        for (command, prefix) in [
            ("env", ["-i", "/usr/bin/docker", "run", "node:22"].as_slice()),
            (
                "env",
                ["-i", "/usr/bin/docker", "run", "example.org/node@sha256:abcd"].as_slice(),
            ),
            ("launcher", ["run", "node:22"].as_slice()),
        ] {
            for options in [
                ["-e", "inline_literal"].as_slice(),
                ["-einline_literal"].as_slice(),
                ["-e=inline_literal"].as_slice(),
                ["-E", "inline_literal"].as_slice(),
                ["-p", "inline_literal"].as_slice(),
                ["--eval=inline_literal"].as_slice(),
                ["--print", "inline_literal"].as_slice(),
            ] {
                let args = prefix.iter().chain(options).collect::<Vec<_>>();
                let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
                let Err(error) = parse(&input.to_string()) else {
                    panic!("inline switch must be rejected");
                };
                assert!(matches!(error, Error::PossibleSecret));
                assert!(!error.to_string().contains("inline_literal"));
            }
        }
    }

    #[test]
    fn permits_wrapped_python_only_at_the_interpreter_position() {
        for (command, args) in [
            ("env", vec!["python3", "-u", "server.py"]),
            ("uv", vec!["run", "python", "-u", "server.py"]),
            ("docker", vec!["run", "-e", "DOCS_TOKEN", "mydocs/server"]),
        ] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
            assert!(parse(&input.to_string()).is_ok(), "{command}");
        }
        for (command, args) in [
            ("env", vec!["python3", "server.py", "-u", "private-value"]),
            ("uv", vec!["run", "python", "server.py", "-u", "private-value"]),
            ("docs", vec!["python", "-u", "private-value"]),
        ] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
            assert!(matches!(parse(&input.to_string()), Err(Error::PossibleSecret)));
        }
    }

    #[test]
    fn permits_interpreter_switches_with_known_meanings() {
        for (command, args) in [
            ("python3.12", ["-u", "server.py"]),
            ("python.exe", ["-u", "server.py"]),
            ("java", ["-jar", "server.jar"]),
        ] {
            let input = serde_json::json!({"type": "stdio", "name": "docs", "command": command, "args": args});
            assert!(parse(&input.to_string()).is_ok(), "{command}");
        }
        let input = serde_json::json!({
            "type": "stdio", "name": "docs", "command": "python",
            "args": ["-u", "server.py", "-u", "alice:private-value"],
        });
        assert!(matches!(parse(&input.to_string()), Err(Error::PossibleSecret)));
        for option in ["-p", "-k"] {
            let input = serde_json::json!({
                "type": "stdio", "name": "docs", "command": "docs", "args": [option, "private-value"],
            });
            assert!(matches!(parse(&input.to_string()), Err(Error::PossibleSecret)));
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
