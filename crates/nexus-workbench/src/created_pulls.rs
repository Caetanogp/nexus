//! The pull requests a session's agent opened from its shell. A finished `gh pr create` (or `glab mr create`) prints
//! the new pull request's URL on a line of its own, and the session saves that URL at once
//! (`Workbench::link_created_pull_request`). The pull request watch then reads that exact pull request. It does not
//! guess from the folder's branch, and it does not wait for the turn to end. A session in its project's folder gets
//! its link this way too. The rules follow T3 Code's `changeRequestsCreatedBy` (MIT).
//!
//! A URL counts only when the command surely created it:
//! - a create command runs at the start of a command, not as text (`echo "gh pr create"`, a quoted string, a heredoc
//!   body or a comment);
//! - the URL is alone on its line, and it is a request of the host whose create command ran;
//! - no other command in the script names its number (`gh pr view 12` names one that existed before);
//! - no other command lists requests (`gh pr list`, a `gh api` read);
//! - there are no more URLs of a host than its create commands ran, unless a create runs in a loop
//!   (`for b in a b; do gh pr create --head "$b"; done`).
//!
//! A `gh api` POST to `repos/o/r/pulls` (or `glab api` to `projects/<id>/merge_requests`) is a create too. It prints
//! the new request as JSON, so its `html_url` (`web_url`) counts as well as a URL alone on its line.
//!
//! An agent given Nexus's shared terminal (terminal/tools.rs) runs its commands with `terminal_run` instead of its own
//! shell, and reads what they printed with `terminal_read`, often in a later call. Each of their results names the
//! command (`terminal.command`) beside the output it carries, so each is read by the same rules ([`terminal_created`]).
//!
//! Claude Code runs a background command (`run_in_background`, or one the person moved to the background) and answers
//! with its id and output file at once. The agent reads the output later with `TaskOutput` (`BashOutput` before), with
//! `Read` on the file, or with `cat`/`tail` on it. Each of those results is read by the same rules, for the command
//! that started it.
//!
//! The same results show the branches a `git push` pushed (pushed_branches.rs): the session saves them, so the pull
//! request watch can find a pull request whose URL the session never saw. They also show the pull requests the agent
//! merged, checked out, readied or reviewed (created_pulls_worked.rs), which the session links too.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::event::WbEvent;
use crate::pushed_branches::PushedBranch;

#[path = "created_pulls_worked.rs"]
mod worked;
pub use worked::WorkedPull;

/// The tool every agent's shell command is named by (Claude Code's name; codex.rs and acp.rs use it too).
const SHELL_TOOL: &str = "Bash";
/// The shared terminal's tools whose results carry a command's output (terminal/tools.rs).
const TERMINAL_TOOLS: [&str; 2] = ["terminal_run", "terminal_read"];
/// Claude Code's tools that read a background command's output, and the input field that names the command.
const OUTPUT_TOOLS: [&str; 2] = ["TaskOutput", "BashOutput"];
const OUTPUT_IDS: [&str; 3] = ["task_id", "bash_id", "shell_id"];
/// Claude Code's file reader: a background command's output file read through it is that command's output.
const READ_TOOL: &str = "Read";

/// A host's CLI, the words that open a request with it, and the path of a request's URL.
struct Create {
    program: &'static str,
    words: [&'static str; 2],
    path: &'static str,
}

const CREATES: [Create; 2] = [
    Create {
        program: "gh",
        words: ["pr", "create"],
        path: "/pull/",
    },
    Create {
        program: "glab",
        words: ["mr", "create"],
        path: "/-/merge_requests/",
    },
];

/// Commands that print other requests' URLs: a URL beside them proves nothing. A `gh api` or `glab api` read does too
/// ([`api_of`]).
const LISTS: [&[&str]; 4] = [
    &["gh", "pr", "list"],
    &["gh", "pr", "status"],
    &["gh", "search", "prs"],
    &["glab", "mr", "list"],
];

/// The REST collection each host's `api` command opens a request in, and its path's length: `repos/o/r/pulls` and
/// `projects/<id>/merge_requests`. In [`CREATES`]'s order.
const API_CREATES: [(&str, &str, usize); 2] = [("repos", "pulls", 4), ("projects", "merge_requests", 3)];

/// The words that open a loop, and the one that closes it.
const LOOPS: [&str; 4] = ["for", "while", "until", "select"];

/// The commands of a running session that may open a request, until their output comes back.
#[derive(Debug, Default)]
pub(crate) struct Commands {
    /// Shell commands that may open a request, by tool call.
    shell: HashMap<String, String>,
    /// The shared terminal's calls, whose results name their command themselves.
    terminal: HashSet<String>,
    /// Background shell commands that may open a request, by their id and by their output file.
    background: HashMap<String, String>,
    /// Calls that read a background command's output, with that command.
    reads: HashMap<String, String>,
}

/// What a command's output showed: the requests it created, the branches it pushed (pushed_branches.rs), and the
/// requests it worked on (created_pulls_worked.rs).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    pub created: Vec<String>,
    pub pushed: Vec<PushedBranch>,
    pub worked: Vec<WorkedPull>,
}

impl Found {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.pushed.is_empty() && self.worked.is_empty()
    }
}

/// What `command` created, pushed and worked on, from its `output`; `succeeded`: it exited 0.
fn found(command: &str, output: &str, succeeded: bool) -> Found {
    Found {
        created: created_by(command, output),
        pushed: if runs_push(command) {
            crate::pushed_branches::pushed_in(output)
        } else {
            Vec::new()
        },
        worked: worked::worked_by(command, output, succeeded),
    }
}

/// Whether the command may work on a pull request (`gh pr merge`).
fn mentions_work(command: &str) -> bool {
    command.contains("gh") && command.contains("pr")
}

/// The exit code Claude Code's `TaskOutput` (`BashOutput`) shows: `<exit_code>0</exit_code>`.
fn task_exit_code(output: &str) -> Option<i64> {
    let (_, rest) = output.split_once("<exit_code>")?;
    let (code, _) = rest.split_once("</exit_code>")?;
    code.trim().parse().ok()
}

impl Commands {
    /// Takes in one of the session's events. When a command's output comes, returns what it created and pushed.
    pub(crate) fn event(&mut self, event: &WbEvent) -> Found {
        match event {
            WbEvent::Tool { id, name, input, .. } if name == SHELL_TOOL => {
                let Some(command) = input.get("command").and_then(Value::as_str) else {
                    return Found::default();
                };
                if let Some(started) = self.reading_file(command) {
                    // `cat`/`tail` on a background command's output file.
                    self.reads.insert(id.clone(), started);
                } else if mentions_create(command) || mentions_push(command) || mentions_work(command) {
                    self.shell.insert(id.clone(), command.to_string());
                }
                Found::default()
            }
            WbEvent::Tool { id, name, .. } if is_terminal_tool(name) => {
                self.terminal.insert(id.clone());
                Found::default()
            }
            WbEvent::Tool { id, name, input, .. } if OUTPUT_TOOLS.contains(&name.as_str()) => {
                let started = OUTPUT_IDS
                    .iter()
                    .find_map(|field| input.get(*field).and_then(Value::as_str))
                    .and_then(|shell| self.background.get(shell));
                if let Some(started) = started {
                    self.reads.insert(id.clone(), started.clone());
                }
                Found::default()
            }
            WbEvent::Tool { id, name, input, .. } if name == READ_TOOL => {
                let started = input
                    .get("file_path")
                    .and_then(Value::as_str)
                    .and_then(|path| self.background.get(path));
                if let Some(started) = started {
                    self.reads.insert(id.clone(), started.clone());
                }
                Found::default()
            }
            WbEvent::ToolResult {
                id, output, is_error, ..
            } => {
                let is_error = *is_error;
                if self.terminal.remove(id) {
                    return terminal_created(output);
                }
                if let Some(command) = self.reads.remove(id) {
                    // Only `TaskOutput` shows the exit code; a file read shows none.
                    let succeeded = !is_error && task_exit_code(output) == Some(0);
                    return found(&command, &without_line_numbers(&without_escapes(output)), succeeded);
                }
                let Some(command) = self.shell.remove(id) else {
                    return Found::default();
                };
                let started = backgrounded(output);
                if started.is_empty() {
                    return found(&command, output, !is_error);
                }
                for key in started {
                    self.background.insert(key, command.clone());
                }
                Found::default()
            }
            _ => Found::default(),
        }
    }

    /// The background command whose output file `command` reads, if it names one.
    fn reading_file(&self, command: &str) -> Option<String> {
        self.background
            .iter()
            .find(|(key, _)| key.contains('/') && command.contains(key.as_str()))
            .map(|(_, started)| started.clone())
    }
}

/// The id and output file Claude Code gave a command it runs in the background: "Command running in background with
/// ID: b1. Output is being written to: /tmp/…/b1.output." (or "Command was manually backgrounded by user with ID: …").
/// Empty for a command that ran in the foreground.
fn backgrounded(output: &str) -> Vec<String> {
    let head = output.trim_start();
    if !(head.starts_with("Command running in background") || head.starts_with("Command was manually backgrounded")) {
        return Vec::new();
    }
    let mut keys: Vec<String> = crate::crew_fold::shell_id(head).into_iter().collect();
    if let Some((_, rest)) = head.split_once("Output is being written to:") {
        let path = rest.split_whitespace().next().unwrap_or_default();
        let path = path.strip_suffix('.').unwrap_or(path);
        if !path.is_empty() {
            keys.push(path.to_string());
        }
    }
    keys
}

/// A file as Claude Code's `Read` shows it, without the line number before each line (`     1\t…` or `     1→…`).
fn without_line_numbers(text: &str) -> String {
    text.lines()
        .map(|line| {
            let rest = line.trim_start();
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return line;
            }
            let after = &rest[digits..];
            after
                .strip_prefix('\t')
                .or_else(|| after.strip_prefix('→'))
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `name` is one of [`TERMINAL_TOOLS`], as an agent names an MCP tool: bare, `mcp__nexus_app__terminal_read`
/// (Claude Code) or `nexus_app.terminal_read`.
fn is_terminal_tool(name: &str) -> bool {
    crate::orchestra::logged_app_tool(name).is_some_and(|tool| TERMINAL_TOOLS.contains(&tool))
}

/// The URLs a shared-terminal result shows its command created: `terminal_read`'s `{"terminal": {"command"}, "output"}`,
/// or `terminal_run`'s command record, which has no output yet. A summary of the output (`reviewed_summary`) is not
/// the command's own words, and counts for nothing.
fn terminal_created(result: &str) -> Found {
    let Ok(value) = serde_json::from_str::<Value>(result.trim()) else {
        return Found::default();
    };
    let terminal = value
        .get("terminal")
        .filter(|terminal| terminal.is_object())
        .unwrap_or(&value);
    let (Some(command), Some(output)) = (
        terminal.get("command").and_then(Value::as_str),
        value.get("output").and_then(Value::as_str),
    ) else {
        return Found::default();
    };
    if value.get("outputKind").and_then(Value::as_str) == Some("reviewed_summary") {
        return Found::default();
    }
    let succeeded = terminal.get("exitCode").and_then(Value::as_i64) == Some(0);
    found(command, &without_escapes(output), succeeded)
}

/// Terminal output without its escape sequences (colors, cursor moves, `ESC ] … BEL` titles): a URL a PTY painted is
/// still alone on its line. Carriage returns separate redraws, so a spinner cannot prefix the URL.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(if c == '\r' { '\n' } else { c });
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte in `@`..=`~`.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC (and DCS, APC, PM, SOS): up to BEL or `ESC \`.
            Some(']' | 'P' | '_' | '^' | 'X') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A cheap first look: whether the command may run a create command (or a `gh api` one) at all.
fn mentions_create(command: &str) -> bool {
    (command.contains("create") || command.contains("api")) && (command.contains("gh") || command.contains("glab"))
}

/// A cheap first look: whether the command may run `git push`.
fn mentions_push(command: &str) -> bool {
    command.contains("git") && command.contains("push")
}

/// Whether `command` runs `git push` (past `-C <dir>`, `-c <key=value>` and other options), not as text.
fn runs_push(command: &str) -> bool {
    if !mentions_push(command) {
        return false;
    }
    let script = strip_heredocs(&unwrap_shell(command));
    segments(&script).into_iter().any(|segment| {
        code(segment).split(['(', ')', '`', '{', '}']).any(|part| {
            let words: Vec<&str> = part.split_whitespace().collect();
            let words = command_words(&words);
            let Some((first, rest)) = words.split_first() else {
                return false;
            };
            if program(first) != "git" {
                return false;
            }
            let mut rest = rest.iter();
            while let Some(word) = rest.next() {
                match *word {
                    "-C" | "-c" => {
                        rest.next();
                    }
                    _ if word.starts_with('-') => {}
                    word => return word == "push",
                }
            }
            false
        })
    })
}

/// The URLs of the requests that `command` created, from its `output`. Empty when it is not sure.
pub fn created_by(command: &str, output: &str) -> Vec<String> {
    if !mentions_create(command) {
        return Vec::new();
    }
    let script = strip_heredocs(&unwrap_shell(command));
    // Per host (in `CREATES`' order): how many create commands run, and whether one runs in a loop.
    let mut runs = [0usize; CREATES.len()];
    let mut looped = [false; CREATES.len()];
    let mut through_api = false;
    let mut others: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    for segment in segments(&script) {
        let code = code(segment);
        let mut creates = 0;
        // `$(…)`, a backtick, a subshell or a group starts a command of its own.
        for part in code.split(['(', ')', '`', '{', '}']) {
            let words: Vec<&str> = part.split_whitespace().collect();
            match command_words(&words).first() {
                Some(word) if LOOPS.contains(word) => depth += 1,
                Some(&"done") => depth = depth.saturating_sub(1),
                _ => {}
            }
            if lists(&words) {
                return Vec::new();
            }
            if let Some((host, api)) = create_of(&words) {
                creates += 1;
                runs[host] += 1;
                looped[host] |= depth > 0;
                through_api |= api;
            }
        }
        if creates == 0 {
            others.push(segment);
        }
    }
    if runs.iter().all(|&count| count == 0) {
        return Vec::new();
    }
    let mut candidates: Vec<String> = output.lines().map(|line| line.trim().to_string()).collect();
    if through_api {
        candidates.extend(api_urls(output));
    }
    let mut created: Vec<(usize, String)> = Vec::new();
    for url in candidates {
        let Some((host, number)) = request_url(&url) else {
            continue;
        };
        if runs[host] == 0 || others.iter().any(|other| names(other, number)) {
            continue;
        }
        if !created.iter().any(|(_, known)| *known == url) {
            created.push((host, url));
        }
    }
    let too_many = (0..CREATES.len())
        .any(|host| !looped[host] && created.iter().filter(|(of, _)| *of == host).count() > runs[host]);
    if too_many {
        return Vec::new();
    }
    created.into_iter().map(|(_, url)| url).collect()
}

/// The web URL of the request a host's API printed as JSON: GitHub's `html_url`, GitLab's `web_url`. The whole output
/// is one JSON value (pretty or compact), or each line is one (`--paginate`).
fn api_urls(output: &str) -> Vec<String> {
    std::iter::once(output)
        .chain(output.lines())
        .filter_map(|text| serde_json::from_str::<Value>(text.trim()).ok())
        .filter_map(|value| {
            ["html_url", "web_url"]
                .iter()
                .find_map(|field| value.get(*field).and_then(Value::as_str).map(str::to_string))
        })
        .collect()
}

/// The command's words past `NAME=value` assignments and wrappers such as `env`, `time` and `timeout 60`.
fn command_words<'a>(words: &'a [&'a str]) -> &'a [&'a str] {
    let mut rest = words;
    loop {
        match rest {
            [word, more @ ..]
                if is_assignment(word)
                    || matches!(
                        *word,
                        "env" | "time" | "nohup" | "command" | "exec" | "do" | "then" | "else" | "!"
                    ) =>
            {
                rest = more;
            }
            ["timeout", _, more @ ..] => rest = more,
            _ => return rest,
        }
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// The program a command runs, without its folder: `/usr/local/bin/gh` is `gh`.
fn program(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Which host's create command these words run, if any, and whether it is that host's API.
fn create_of(words: &[&str]) -> Option<(usize, bool)> {
    let words = command_words(words);
    let (first, rest) = words.split_first()?;
    if let Some(host) = CREATES
        .iter()
        .position(|create| program(first) == create.program && rest.starts_with(&create.words))
    {
        return Some((host, false));
    }
    api_of(words).filter(|api| api.creates).map(|api| (api.host, true))
}

/// Whether these words run a command that prints other requests' URLs, anywhere in them (`xargs gh pr list`).
fn lists(words: &[&str]) -> bool {
    (0..words.len()).any(|start| {
        let rest = &words[start..];
        LISTS
            .iter()
            .any(|list| rest.len() >= list.len() && program(rest[0]) == list[0] && rest[1..list.len()] == list[1..])
            || api_of(rest).is_some_and(|api| !api.write)
    })
}

/// A host's `api` command: a read, a write, or a write that opens a request.
struct Api {
    host: usize,
    write: bool,
    creates: bool,
}

/// The `gh api …` (`glab api …`) these words start with. A method other than GET is a write; so is a field or an
/// input without a method, which the CLI then sends as POST. A quoted method is unknown, and `graphql` may query
/// anything, so both stay reads.
fn api_of(words: &[&str]) -> Option<Api> {
    let (first, rest) = words.split_first()?;
    let host = CREATES.iter().position(|create| program(first) == create.program)?;
    let ("api", args) = rest.split_first().map(|(word, args)| (*word, args))? else {
        return None;
    };
    let (mut method, mut fields, mut endpoint) = (None::<&str>, false, None::<&str>);
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
            "-X" | "--method" => method = Some(args.next().unwrap_or_default()),
            "-f" | "-F" | "--field" | "--raw-field" | "--input" => {
                fields = true;
                args.next();
            }
            // Flags that take a value.
            "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview" | "--hostname" | "--cache" => {
                args.next();
            }
            _ if arg.starts_with("--method=") => method = arg.strip_prefix("--method="),
            _ if arg.starts_with("-X") => method = arg.strip_prefix("-X"),
            _ if ["--field=", "--raw-field=", "--input=", "-f", "-F"]
                .iter()
                .any(|flag| arg.starts_with(flag)) =>
            {
                fields = true;
            }
            _ if arg.starts_with('-') => {}
            _ => {
                endpoint.get_or_insert(arg);
            }
        }
    }
    let write = match method {
        // GraphQL takes every query as a POST with a field: it may read anything.
        _ if endpoint == Some("graphql") => false,
        Some("''") => false,
        Some(method) => !method.eq_ignore_ascii_case("GET"),
        None => fields,
    };
    let posts = write && method.is_none_or(|method| method.eq_ignore_ascii_case("POST"));
    let creates = posts && endpoint.is_some_and(|endpoint| opens_request(host, endpoint));
    Some(Api { host, write, creates })
}

/// Whether `endpoint` is the host's collection of requests: `repos/o/r/pulls`, `projects/42/merge_requests`.
fn opens_request(host: usize, endpoint: &str) -> bool {
    let (root, collection, length) = API_CREATES[host];
    let path = endpoint.trim_start_matches('/');
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() == length
        && parts.first() == Some(&root)
        && parts.last() == Some(&collection)
        && parts.iter().all(|part| !part.is_empty())
}

/// Unwraps Codex's `/bin/zsh -lc '<script>'` into the script it runs; any other input is the script.
fn unwrap_shell(input: &str) -> String {
    let trimmed = input.trim_start();
    let mut parts = trimmed.splitn(3, char::is_whitespace);
    let (Some(shell), Some(flag), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return input.to_string();
    };
    let is_shell = matches!(program(shell), "sh" | "bash" | "zsh" | "dash" | "ksh");
    let rest = rest.trim_start();
    if !is_shell || !matches!(flag, "-c" | "-lc") || !rest.starts_with(['"', '\'']) {
        return input.to_string();
    }
    // One shell word, quoted in pieces such as `"a "'b'" c"`.
    let mut script = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => script.extend(chars.by_ref().take_while(|&c| c != '\'')),
            '"' => {
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(next @ ('"' | '\\' | '$' | '`')) => script.push(next),
                            Some(next) => {
                                script.push('\\');
                                script.push(next);
                            }
                            None => {}
                        },
                        _ => script.push(c),
                    }
                }
            }
            '\\' => script.extend(chars.next()),
            c if c.is_whitespace() => break,
            c => script.push(c),
        }
    }
    script
}

/// The script without its heredoc bodies: text a command reads, not commands it runs. The `<<` stays.
fn strip_heredocs(script: &str) -> String {
    let mut out = String::new();
    let mut rest = script;
    while let Some(at) = rest.find("<<") {
        let after = &rest[at + 2..];
        if let Some(word) = after.strip_prefix('<') {
            // `<<<` is a here-string: one word, no body.
            out.push_str(&rest[..at + 3]);
            rest = word;
            continue;
        }
        let marker = after.strip_prefix('-').unwrap_or(after).trim_start_matches([' ', '\t']);
        let marker = marker.trim_start_matches(['\'', '"']);
        let word: String = marker
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        // A delimiter is a word, such as `EOF`: `1<<2` is a shift.
        if !word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            out.push_str(&rest[..at + 2]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..at + 2]);
        // The rest of the marker's line stays: it holds the command's other words.
        let Some(line_end) = after.find('\n') else {
            out.push_str(after);
            return out;
        };
        out.push_str(&after[..=line_end]);
        let mut body = &after[line_end + 1..];
        rest = "";
        while !body.is_empty() {
            let (line, next) = body.split_once('\n').unwrap_or((body, ""));
            body = next;
            if line.trim() == word {
                rest = body;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The script split at `&&`, `||`, `;`, `|` and new lines that sit outside quotes.
fn segments(script: &str) -> Vec<&str> {
    let bytes = script.as_bytes();
    let mut segments = Vec::new();
    let (mut start, mut index) = (0, 0);
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if byte == b'\\' && open == b'"' {
                index += 1;
            } else if byte == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'\\' => index += 1,
            b'&' | b'|' if bytes.get(index + 1) == Some(&byte) => {
                segments.push(&script[start..index]);
                index += 2;
                start = index;
                continue;
            }
            b';' | b'|' | b'\n' => {
                segments.push(&script[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    segments.push(&script[start.min(script.len())..]);
    segments
}

/// The commands a segment runs, without the text it carries: each quoted string becomes `''`, and comments go.
fn code(segment: &str) -> String {
    let mut out = String::new();
    let mut chars = segment.chars().peekable();
    let mut word_start = true;
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                }
                out.push_str("''");
            }
            '"' => {
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
                out.push_str("''");
            }
            '\\' => {
                out.push(c);
                out.extend(chars.next());
            }
            '#' if word_start => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            c => out.push(c),
        }
        word_start = out.ends_with(|c: char| c.is_whitespace() || "();&|".contains(c));
    }
    out
}

/// Whether `url` is a GitHub pull request's URL, and nothing more.
pub(crate) fn is_github_pull(url: &str) -> bool {
    request_url(url).is_some_and(|(host, _)| CREATES[host].program == "gh")
}

/// A request URL alone on its line: which host's, and its number.
fn request_url(url: &str) -> Option<(usize, u64)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    if rest.contains(char::is_whitespace) {
        return None;
    }
    CREATES.iter().enumerate().find_map(|(index, create)| {
        let (repository, number) = rest.split_once(create.path)?;
        // A host, then at least an owner and a repository.
        if repository.split('/').filter(|part| !part.is_empty()).count() < 3 {
            return None;
        }
        let number = number.strip_suffix('/').unwrap_or(number);
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some((index, number.parse().ok()?))
    })
}

/// Whether `text` names `number` as a word of its own (`gh pr view 12`, `#12`, `…/pull/12`), not inside another.
fn names(text: &str, number: u64) -> bool {
    let number = number.to_string();
    text.match_indices(&number).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + number.len()..].chars().next();
        before.is_none_or(|c| c.is_whitespace() || "#/=(\"'".contains(c))
            && after.is_none_or(|c| c.is_whitespace() || ");&|/\"'".contains(c))
    })
}

#[cfg(test)]
#[path = "created_pulls_tests.rs"]
mod tests;
