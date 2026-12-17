//! The pull requests a session's agent worked on without opening them: it merged, checked out, readied or reviewed
//! them with `gh pr merge|checkout|ready|review`. The session links those too, as it links the ones it opened.
//!
//! A pull request counts when:
//! - the command names it, as a URL, as `-R o/r` and a number, or as a number in the folder the command ran in (`cd`),
//!   and the command succeeded;
//! - or `gh` printed its success line for it (`✓ Merged pull request o/r#12`, `✓ Approved pull request #12`), which it
//!   prints only on success.
//!
//! List and search commands never count: only those four subcommands are read. A number with no repository is
//! resolved by the session with `gh pr view` in that folder (`Workbench::link_worked_pull_request`).

use super::{CREATES, code, command_words, program, request_url, segments, strip_heredocs, unwrap_shell};

/// A pull request the session's agent worked on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkedPull {
    Url(String),
    /// A number with no repository named, and the folder the command ran in: a path relative to the session's folder
    /// (`cd sub`), an absolute one, or None for the session's folder itself.
    Number {
        number: u64,
        dir: Option<String>,
    },
}

/// The `gh pr` subcommands that work on one pull request.
const SUBCOMMANDS: [&str; 4] = ["merge", "checkout", "ready", "review"];

/// Their flags that take a value.
const VALUED: [&str; 12] = [
    "-b",
    "--body",
    "-F",
    "--body-file",
    "-t",
    "--subject",
    "-A",
    "--author-email",
    "--match-head-commit",
    "--branch",
    "-R",
    "--repo",
];

/// The words before the reference in `gh`'s success lines.
const DONE: [&str; 6] = [
    "Merged pull request ",
    "Squashed and merged pull request ",
    "Rebased and merged pull request ",
    "Approved pull request ",
    "Reviewed pull request ",
    "Requested changes to pull request ",
];

/// What follows the reference in `gh`'s lines that start with "Pull request".
const PULL_REQUEST_DONE: [&str; 4] = [
    "will be automatically merged",
    "will be added to the merge queue",
    "is marked as \"ready for review\"",
    "was already merged",
];

/// One `gh pr <subcommand>` the script runs: the repository it names, its selector, and the folder it runs in.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    /// `(host, owner/repo)` from `-R`.
    repo: Option<(String, String)>,
    selector: Option<String>,
    /// None: unknown (`cd "$dir"`); Some(None): the session's folder.
    dir: Option<Option<String>>,
}

/// The pull requests `command` worked on, from its words when it `succeeded` and from what it printed.
pub fn worked_by(command: &str, output: &str, succeeded: bool) -> Vec<WorkedPull> {
    if !(command.contains("gh") && command.contains("pr")) {
        return Vec::new();
    }
    let script = strip_heredocs(&unwrap_shell(command));
    let mut dir: Option<Option<String>> = Some(None);
    let codes: Vec<String> = segments(&script).into_iter().map(code).collect();
    let mut runs: Vec<Run> = Vec::new();
    for code in &codes {
        for part in code.split(['(', ')', '`', '{', '}']) {
            let words: Vec<&str> = part.split_whitespace().collect();
            let words = command_words(&words);
            match words {
                ["cd", target] => dir = moved(&dir, target),
                ["cd", ..] => dir = None,
                [first, "pr", sub, args @ ..] if program(first) == "gh" && SUBCOMMANDS.contains(sub) => {
                    runs.push(run(args, dir.clone()));
                }
                _ => {}
            }
        }
    }
    if runs.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<WorkedPull> = Vec::new();
    let mut add = |pull: WorkedPull| {
        if !found.contains(&pull) {
            found.push(pull);
        }
    };
    if succeeded {
        for run in &runs {
            if let Some(pull) = run.selector.as_deref().and_then(|selector| selected(selector, run)) {
                add(pull);
            }
        }
    }
    // A success line's reference belongs to the run that printed it: with runs in different places, only a
    // reference that names its repository can be told apart.
    let context = runs
        .iter()
        .all(|run| run.repo == runs[0].repo && run.dir == runs[0].dir)
        .then(|| runs[0].clone());
    for line in output.lines() {
        let Some(reference) = success_reference(line) else {
            continue;
        };
        let pull = match reference.split_once('#') {
            Some(("", number)) => context.as_ref().and_then(|run| number_in(number.parse().ok()?, run)),
            Some((repository, number)) => {
                let host = context
                    .as_ref()
                    .and_then(|run| run.repo.as_ref())
                    .map_or("github.com", |(host, _)| host.as_str());
                number
                    .parse::<u64>()
                    .ok()
                    .filter(|_| is_repository(repository))
                    .map(|number| WorkedPull::Url(format!("https://{host}/{repository}/pull/{number}")))
            }
            None => None,
        };
        if let Some(pull) = pull {
            add(pull);
        }
    }
    found
}

/// The folder after `cd target`: relative to the last one, or absolute. Unknown for a variable, a quoted path, `~`
/// or `-`.
fn moved(dir: &Option<Option<String>>, target: &str) -> Option<Option<String>> {
    let plain = !target.is_empty() && !target.contains(['$', '\'', '"', '~', '`', '*']) && target != "-";
    if !plain {
        return None;
    }
    if target.starts_with('/') {
        return Some(Some(target.to_string()));
    }
    match dir.as_ref()? {
        Some(last) => Some(Some(format!("{}/{target}", last.trim_end_matches('/')))),
        None => Some(Some(target.to_string())),
    }
}

/// A `gh pr <subcommand>`'s repository and selector.
fn run(args: &[&str], dir: Option<Option<String>>) -> Run {
    let mut run = Run {
        repo: None,
        selector: None,
        dir,
    };
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        if arg == "-R" || arg == "--repo" {
            run.repo = args.next().and_then(repository_arg);
        } else if let Some(repo) = arg.strip_prefix("--repo=") {
            run.repo = repository_arg(repo);
        } else if VALUED.contains(&arg) {
            args.next();
        } else if !arg.starts_with('-') && run.selector.is_none() {
            run.selector = Some(arg.to_string());
        }
    }
    run
}

/// `-R`'s `[host/]owner/repo`.
fn repository_arg(text: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = text.split('/').collect();
    match parts.as_slice() {
        [owner, repo] if is_repository(&format!("{owner}/{repo}")) => {
            Some(("github.com".to_string(), format!("{owner}/{repo}")))
        }
        [host, owner, repo] if !host.is_empty() && is_repository(&format!("{owner}/{repo}")) => {
            Some((host.to_ascii_lowercase(), format!("{owner}/{repo}")))
        }
        _ => None,
    }
}

/// Whether `text` is `owner/repo`, in the characters GitHub allows.
fn is_repository(text: &str) -> bool {
    let parts: Vec<&str> = text.split('/').collect();
    parts.len() == 2
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
}

/// The pull request a selector names: a GitHub URL, or a number (`12`, `#12`). A branch name names none.
fn selected(selector: &str, run: &Run) -> Option<WorkedPull> {
    if let Some((host, _)) = request_url(selector) {
        return (CREATES[host].program == "gh").then(|| WorkedPull::Url(selector.to_string()));
    }
    let number = selector.strip_prefix('#').unwrap_or(selector);
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number_in(number.parse().ok()?, run)
}

/// Pull request `number` where `run` ran: in its `-R` repository, else in its folder.
fn number_in(number: u64, run: &Run) -> Option<WorkedPull> {
    if let Some((host, repository)) = &run.repo {
        return Some(WorkedPull::Url(format!("https://{host}/{repository}/pull/{number}")));
    }
    let dir = run.dir.clone()?;
    Some(WorkedPull::Number { number, dir })
}

/// The reference in one of `gh`'s success lines: `o/r#12` or `#12`.
fn success_reference(line: &str) -> Option<&str> {
    let text = line.trim().trim_start_matches(['✓', '-', '+', '!']).trim_start();
    if let Some(rest) = DONE.iter().find_map(|done| text.strip_prefix(done)) {
        return reference(rest).map(|(reference, _)| reference);
    }
    let rest = text.strip_prefix("Pull request ")?;
    let (reference, after) = reference(rest)?;
    PULL_REQUEST_DONE
        .iter()
        .any(|done| after.contains(done))
        .then_some(reference)
}

/// The `o/r#12` or `#12` a text starts with, and the rest.
fn reference(text: &str) -> Option<(&str, &str)> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let (reference, rest) = text.split_at(end);
    let reference = reference.trim_end_matches([',', '.', ':']);
    let (repository, number) = reference.split_once('#')?;
    let numeric = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (numeric && (repository.is_empty() || is_repository(repository))).then_some((reference, rest))
}

#[cfg(test)]
#[path = "created_pulls_worked_tests.rs"]
mod tests;
