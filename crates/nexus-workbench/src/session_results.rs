//! Reading a batch of results back: the escaped frames [`crate::linked::results`] writes into a parent's log, as the
//! reports the parent's transcript shows, one card per linked session.
//!
//! The tests are in `session_results/tests.rs`. A partial or malformed batch reads as no batch,
//! so the app shows the original text and loses no report. Every value is decoded as text, never as markup.
//!
//! No I/O and no screen code here.

use crate::branch_changes::{ChangedFile, DiffStat};
use crate::event::SessionAgent;
use crate::linked::results::{RESULTS_HEADER, ResultStatus};
use crate::turn_files::FileStatus;

#[cfg(test)]
mod tests;

/// One linked session's report in a batch. Everything after `text` is read from what newer cores add to a frame
/// ([`crate::linked::results::SessionResult::frame`]): absent (None, empty) in an older one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    pub session_id: String,
    pub title: String,
    pub agent: SessionAgent,
    pub status: ResultStatus,
    /// Its last message.
    pub text: String,
    /// A report it sent on its own (`report_to_parent`), not the end of a turn.
    pub report: bool,
    pub branch: Option<String>,
    /// What its branch was made from.
    pub base: Option<String>,
    /// What its branch changed against `base`, in all.
    pub stat: Option<DiffStat>,
    /// Its Tests line.
    pub tests: Option<String>,
    /// The changed files the frame lists, at most what fits its list.
    pub files: Vec<ChangedFile>,
    /// How many more files changed than `files` lists.
    pub more_files: u32,
}

impl ReadResult {
    /// How its status reads on its card.
    pub fn status_label(&self) -> &'static str {
        match self.status {
            ResultStatus::Completed => "Completed",
            ResultStatus::Failed => "Failed",
            ResultStatus::Stopped => "Stopped",
            ResultStatus::Stalled => "Stalled",
            ResultStatus::Waiting => "Waiting",
        }
    }
}

/// Whether `text` opens with the header of a batch of results (`isResultBatch`).
pub fn is_result_batch(text: &str) -> bool {
    text.strip_prefix(RESULTS_HEADER)
        .is_some_and(|rest| rest.starts_with('\n'))
}

/// The reports of a batch (`sessionResults`), or None when `text` is not a whole, well-formed batch.
pub fn session_results(text: &str) -> Option<Vec<ReadResult>> {
    if !is_result_batch(text) {
        return None;
    }
    let mut rest = text[RESULTS_HEADER.len()..].trim();
    let mut results = Vec::new();
    while !rest.is_empty() {
        let (result, after) = frame(rest)?;
        results.push(result);
        rest = after.trim_start();
    }
    (!results.is_empty()).then_some(results)
}

/// The results a message from session `from` brings into session `on_screen` (`ownResults`), or None when it is not
/// a batch of results there. `parent_of` answers for a known session with its parent, and None for one it does not
/// know (deleted, or not read yet).
///
/// The core logs a batch in the parent's own log with `from` = its first child. A message from a known session that is
/// not a child of `on_screen` reads as a plain message with all its text. Of the frames, those of a known session that
/// is not a child of `on_screen` drop; a deleted session's frames stay, so a real batch stays a batch after its child
/// goes. Each frame keeps its original index so filtering cannot move state between rows.
pub fn own_results<'a>(
    results: Option<Vec<ReadResult>>,
    from: &str,
    on_screen: Option<&str>,
    parent_of: impl Fn(&str) -> Option<Option<&'a str>>,
) -> Option<Vec<(usize, ReadResult)>> {
    let on_screen = on_screen?;
    let strange = |id: &str| parent_of(id).is_some_and(|parent| parent != Some(on_screen));
    let results = results?;
    if strange(from) {
        return None;
    }
    let own: Vec<_> = results
        .into_iter()
        .enumerate()
        .filter(|(_, result)| !strange(&result.session_id))
        .collect();
    (!own.is_empty()).then_some(own)
}

/// One frame at the start of `text`, and what follows it.
fn frame(text: &str) -> Option<(ReadResult, &str)> {
    let rest = text.strip_prefix("<nexus-session-result session=\"")?;
    let (session_id, rest) = value(rest)?;
    let rest = rest.strip_prefix(" title=\"")?;
    let (title, rest) = value(rest)?;
    let rest = rest.strip_prefix(" agent=\"")?;
    let (agent, rest) = value(rest)?;
    // Every agent a frame is written for: the orchestra starts Nexus children too (`orchestra::tools::child_agent`).
    let agent = SessionAgent::parse(agent)?;
    let rest = rest.strip_prefix(" status=\"")?;
    let (status, rest) = value(rest)?;
    let status = match status {
        "completed" => ResultStatus::Completed,
        "stopped" => ResultStatus::Stopped,
        "failed" => ResultStatus::Failed,
        "stalled" => ResultStatus::Stalled,
        "waiting" => ResultStatus::Waiting,
        _ => return None,
    };
    let rest = rest.strip_prefix(" seq=\"")?;
    let (seq, rest) = value(rest)?;
    // A report's is negative: its queue id, negated.
    let seq = seq.strip_prefix('-').unwrap_or(seq);
    let digits = seq.bytes().all(|byte| byte.is_ascii_digit());
    if seq.is_empty() || seq.starts_with('0') || !digits {
        return None;
    }
    // The attributes added after the first five, each optional; one this reader does not know is skipped.
    let mut result = ReadResult {
        session_id: decode(session_id),
        title: decode(title),
        agent,
        status,
        text: String::new(),
        report: false,
        branch: None,
        base: None,
        stat: None,
        tests: None,
        files: Vec::new(),
        more_files: 0,
    };
    let mut rest = rest;
    let mut stat = DiffStat::default();
    let mut counted = false;
    while let Some(after) = rest.strip_prefix(' ') {
        let (name, after) = after.split_once("=\"")?;
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_') {
            return None;
        }
        let (raw, after) = value(after)?;
        let number = || raw.parse::<u32>().ok();
        match name {
            "report" => result.report = raw == "true",
            "branch" => result.branch = Some(decode(raw)),
            "base" => result.base = Some(decode(raw)),
            "tests" => result.tests = Some(decode(raw)),
            "files" => (stat.files, counted) = (number()?, true),
            "added" => stat.added = number()?,
            "removed" => stat.removed = number()?,
            "uncommitted" => stat.uncommitted = raw == "true",
            _ => {}
        }
        rest = after;
    }
    result.stat = counted.then_some(stat);
    let rest = rest.strip_prefix('>')?;
    let end = rest.find(['<', '>'])?;
    let (body, rest) = rest.split_at(end);
    let (body, rest) = match rest.strip_prefix(FILES_OPEN) {
        // The list of files follows the message, on a line of its own.
        Some(list) => {
            let end = list.find(['<', '>'])?;
            let (list, after) = list.split_at(end);
            let after = after.strip_prefix(FILES_CLOSE)?;
            (result.files, result.more_files) = file_lines(list)?;
            (body.strip_suffix('\n').unwrap_or(body), after)
        }
        None => (body, rest),
    };
    let rest = rest.strip_prefix("</nexus-session-result>")?;
    result.text = decode(body);
    Some((result, rest))
}

const FILES_OPEN: &str = "<nexus-session-files>";
const FILES_CLOSE: &str = "</nexus-session-files>";

/// The lines of a frame's file list (`M +30 -10 src/a.rs`), and the count of its last `and N more files` line.
fn file_lines(list: &str) -> Option<(Vec<ChangedFile>, u32)> {
    let mut files = Vec::new();
    let mut more = 0;
    for line in list.lines().filter(|line| !line.is_empty()) {
        if let Some(count) = line.strip_prefix("and ") {
            more = count.split(' ').next()?.parse().ok()?;
            continue;
        }
        let mut parts = line.splitn(4, ' ');
        let status = match parts.next()? {
            "A" => FileStatus::Added,
            "M" => FileStatus::Modified,
            "D" => FileStatus::Deleted,
            "R" => FileStatus::Renamed,
            _ => return None,
        };
        let added = parts.next()?.strip_prefix('+')?.parse().ok()?;
        let removed = parts.next()?.strip_prefix('-')?.parse().ok()?;
        let path = decode(parts.next()?);
        files.push(ChangedFile {
            path,
            added,
            removed,
            status,
        });
    }
    Some((files, more))
}

/// An attribute's value up to its closing quote, holding no `<` or `>`, and what follows the quote.
fn value(text: &str) -> Option<(&str, &str)> {
    let end = text.find(['"', '<', '>'])?;
    let rest = text[end..].strip_prefix('"')?;
    Some((&text[..end], rest))
}

/// The four entities [`crate::linked::results::escape`] writes, read back in one pass.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = [("&amp;", '&'), ("&lt;", '<'), ("&gt;", '>'), ("&quot;", '"')]
            .into_iter()
            .find(|(entity, _)| rest.starts_with(entity));
        match entity {
            Some((entity, ch)) => {
                out.push(ch);
                rest = &rest[entity.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
