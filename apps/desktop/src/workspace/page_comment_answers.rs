//! Nexus's answers in a page's comment threads, held on this computer. Each thread talks to one side chat of the page's
//! session (`page_comment_nexus.rs`), and every message sent there names the comment it is for ([`prompt`]), so the
//! thread reads its answers back from the side chat's log ([`side_answers`]). A side chat only reads: when a comment
//! asks for a change, its answer says so ([`CHANGE_LINE`]) and the change goes to the session ([`change_request`]).
//! Gateway keeps no answer as a comment. An older thread's Ask Nexus marker never shows. No views here.

use std::collections::HashMap;

use super::page_comment_rules::Comment;
use crate::code::Block;
use nexus_workbench::event::TurnStatus;

/// Where Nexus is on one comment sent to it.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Sent, or waiting for an earlier answer, and no answer yet.
    Working,
    /// Nexus's answer.
    Answered(String),
    /// Why there is no answer.
    Failed(String),
}

/// What Nexus's reply says while it works.
pub const WORKING: &str = "Working…";

/// The line a side chat's answer ends with when its comment asks to change the page.
pub const CHANGE_LINE: &str = "[change for the session]";

/// What the thread adds under an answer whose change went to the session.
pub const CHANGE_SENT: &str = "Sent to the session to make this change.";

/// The tag every message to a side chat starts with: which comment it is for.
const TAG: &str = "[page comment ";

/// What the side chat is told about the page a comment is on.
pub struct Page<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub version: Option<u32>,
}

/// One answer read back from a side chat: the comment it answers, the answer, and whether the comment asks to change
/// the page.
#[derive(Debug, Clone, PartialEq)]
pub struct SideAnswer {
    pub comment: String,
    pub answer: Answer,
    pub change: bool,
}

/// An Ask Nexus marker an older build left in a thread: never shown.
pub fn is_marker(comment: &Comment) -> bool {
    !comment.nexus && comment.chat_session_id.is_some()
}

/// The thread a comment is in: its own id for a thread's first comment.
pub fn thread_of(comment: &Comment) -> &str {
    comment.thread_id.as_deref().unwrap_or(&comment.id)
}

/// The message comment `comment` (`text`, on `quote` when it is on a passage) sends to its thread's side chat.
pub fn prompt(page: &Page, comment: &str, text: &str, quote: Option<&str>) -> String {
    let version = page.version.map(|v| format!(", version {v}")).unwrap_or_default();
    let on = quote
        .filter(|quote| !quote.trim().is_empty())
        .map(|quote| format!("It is on this passage: \"{}\"\n", quote.trim()))
        .unwrap_or_default();
    format!(
        "{TAG}{comment}]\nA comment on the Nexus page \"{title}\" ({id}{version}). {on}Answer it as a reply in its comment \
         thread: short and plain, no headings. Read the page with getPageSource when you need it.\nIf it asks to change \
         the page, you cannot change it here: say in a sentence or two what will change, then end with this line \
         alone: {CHANGE_LINE}\n\n{text}",
        title = page.title,
        id = page.id,
    )
}

/// The first message of a session started for a page no session on this computer made: its comment threads fork
/// their side chats from it.
pub fn session_prompt(page: &Page) -> String {
    format!(
        "This session holds the comment threads on the Nexus page \"{title}\" ({id}). Each thread talks to you in a side \
         chat of this session, and a change a comment asks for comes here as a message. Read the page now with \
         getPageSource, then answer in one line.",
        title = page.title,
        id = page.id,
    )
}

/// The comment a message to a side chat is for, from its tag.
pub fn asked_comment(message: &str) -> Option<&str> {
    let start = message.find(TAG)? + TAG.len();
    let rest = &message[start..];
    let id = &rest[..rest.find(']')?];
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some(id)
}

/// The answers in a side chat's log: each message the list sent (by its tag) and what Nexus said after it, up to the
/// turn's end. The last one still running is working; a turn that failed or stopped with nothing said failed. Messages
/// the person typed in the side chat answer no comment.
pub fn side_answers(blocks: &[Block]) -> Vec<SideAnswer> {
    let mut answers: Vec<SideAnswer> = Vec::new();
    // The comment the running turn answers, and what it said so far.
    let mut open: Option<(String, Vec<String>, Option<String>)> = None;
    let close = |open: &mut Option<(String, Vec<String>, Option<String>)>,
                 answers: &mut Vec<SideAnswer>,
                 status: Option<TurnStatus>| {
        let Some((comment, said, error)) = open.take() else {
            return;
        };
        let text = said.join("\n\n").trim().to_string();
        let change = text.contains(CHANGE_LINE);
        let text = text.replace(CHANGE_LINE, "").trim().to_string();
        let answer = match status {
            None => Answer::Working,
            Some(_) if !text.is_empty() => Answer::Answered(text),
            Some(TurnStatus::Interrupted) => Answer::Failed("It was stopped.".into()),
            Some(_) => Answer::Failed(error.unwrap_or_else(|| "Nexus sent no answer.".into())),
        };
        answers.push(SideAnswer {
            comment,
            answer,
            change,
        });
    };
    for block in blocks {
        match block {
            Block::User { text, rewound, .. } => {
                // A message sent while a turn ran joins it; the earlier comment gets what was said.
                if open.is_some() {
                    close(&mut open, &mut answers, Some(TurnStatus::Completed));
                }
                open = asked_comment(text)
                    .filter(|_| !rewound)
                    .map(|comment| (comment.to_string(), Vec::new(), None));
            }
            Block::Text(text) => {
                if let Some((_, said, _)) = &mut open {
                    said.push(text.clone());
                }
            }
            Block::Error(error, _) => {
                if let Some((_, _, why)) = &mut open {
                    *why = Some(error.clone());
                }
            }
            Block::Turn { status, .. } => close(&mut open, &mut answers, Some(*status)),
            _ => {}
        }
    }
    close(&mut open, &mut answers, None);
    answers
}

/// What the page's session is asked when comment `text` asks for a change: the side chat's `answer` says what.
pub fn change_request(page: &Page, text: &str, answer: &str) -> String {
    let version = page.version.map(|v| format!(", version {v}")).unwrap_or_default();
    format!(
        "A comment on the Nexus page \"{title}\" ({id}{version}) asks for a change. Read the latest version with \
         getPageSource, make the change, and save it with writePageVersion.\n\nThe comment:\n{quoted}\n\nWhat the \
         comment's side chat says will change:\n{answer}",
        title = page.title,
        id = page.id,
        quoted = text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// `comments` as the threads show them: no marker, and Nexus's reply under each comment it answered.
pub fn with_answers(comments: &[Comment], answers: &HashMap<String, Answer>) -> Vec<Comment> {
    let mut all = Vec::with_capacity(comments.len());
    for comment in comments.iter().filter(|comment| !is_marker(comment)) {
        all.push(comment.clone());
        if let Some(answer) = answers.get(&comment.id) {
            all.push(reply(comment, answer));
        }
    }
    all
}

/// Nexus's reply for `answer`, under `asked`.
fn reply(asked: &Comment, answer: &Answer) -> Comment {
    let body = match answer {
        Answer::Working => WORKING.to_string(),
        Answer::Answered(text) => text.clone(),
        Answer::Failed(why) => format!("I couldn't answer. {why}"),
    };
    Comment {
        id: format!("nexus-answer-{}", asked.id),
        thread_id: Some(thread_of(asked).to_string()),
        author: Some("Nexus".into()),
        mine: false,
        body,
        quote: None,
        prefix: None,
        suffix: None,
        pin: None,
        version: asked.version,
        resolved_at: None,
        // Its place in the thread: right after the comment it answers.
        created_at: asked.created_at.clone(),
        chat_session_id: None,
        nexus: true,
        working: *answer == Answer::Working,
    }
}

#[cfg(test)]
#[path = "page_comment_answers_tests.rs"]
mod tests;
