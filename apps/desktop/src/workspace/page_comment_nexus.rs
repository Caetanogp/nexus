//! Who Nexus talks to in a page's comment threads, and in what order. Each thread talks to one side chat of the page's
//! session, as one conversation: the first comment sent to Nexus in a thread opens the side chat, and every later one
//! goes to it. A side chat answers one message at a time: a comment sent while Nexus works waits for the answer. A page
//! no session on this computer made gets one, started once for all its threads ([`PageSession`]). No views and no calls
//! here; `page_comments_nexus.rs` runs the steps.

use std::collections::{HashMap, VecDeque};

/// What to do next in a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Open the thread's side chat, then send `text` there for comment `comment`.
    Open {
        thread: String,
        comment: String,
        text: String,
    },
    /// Send `text` to side chat `side`, for comment `comment`; its answer shows under that comment.
    Send {
        thread: String,
        side: String,
        comment: String,
        text: String,
    },
}

/// One thread's side chat and the comments waiting for it.
#[derive(Debug, Default)]
struct Line {
    side: Option<String>,
    /// The side chat is opening, or Nexus is answering: the next comment waits.
    busy: bool,
    waiting: VecDeque<(String, String)>,
}

/// Every thread's side chat and queue, for one page.
#[derive(Debug, Default)]
pub struct NexusThreads {
    lines: HashMap<String, Line>,
}

impl NexusThreads {
    /// Comment `comment` (`text`) in `thread` goes to Nexus. `known` is the side chat this computer keeps for the
    /// thread, if any.
    pub fn send(&mut self, thread: &str, known: Option<String>, comment: String, text: String) -> Option<Step> {
        let line = self.lines.entry(thread.to_string()).or_default();
        if line.side.is_none() {
            line.side = known;
        }
        line.waiting.push_back((comment, text));
        self.next(thread)
    }

    /// `side` opened for `thread`: the comment it was opened for goes there.
    pub fn opened(&mut self, thread: &str, side: String, comment: String, text: String) -> Step {
        let line = self.lines.entry(thread.to_string()).or_default();
        line.side = Some(side.clone());
        line.busy = true;
        Step::Send {
            thread: thread.to_string(),
            side,
            comment,
            text,
        }
    }

    /// Nexus answered in `thread`, or the send failed: the next comment waiting goes.
    pub fn done(&mut self, thread: &str) -> Option<Step> {
        if let Some(line) = self.lines.get_mut(thread) {
            line.busy = false;
        }
        self.next(thread)
    }

    /// No side chat opened for `thread`: the comments waiting are dropped, and the next send tries again.
    pub fn not_opened(&mut self, thread: &str) -> Vec<String> {
        self.lines
            .remove(thread)
            .map(|line| line.waiting.into_iter().map(|(comment, _)| comment).collect())
            .unwrap_or_default()
    }

    /// Nexus is answering in `thread` (a side chat read back found a message still open): sends wait for it.
    pub fn working(&mut self, thread: &str, side: String) {
        let line = self.lines.entry(thread.to_string()).or_default();
        line.side = Some(side);
        line.busy = true;
    }

    /// Whether Nexus is answering in `thread`, or its side chat is opening.
    pub fn busy(&self, thread: &str) -> bool {
        self.lines.get(thread).is_some_and(|line| line.busy)
    }

    fn next(&mut self, thread: &str) -> Option<Step> {
        let line = self.lines.get_mut(thread)?;
        if line.busy {
            return None;
        }
        let (comment, text) = line.waiting.pop_front()?;
        line.busy = true;
        Some(match &line.side {
            Some(side) => Step::Send {
                thread: thread.to_string(),
                side: side.clone(),
                comment,
                text,
            },
            None => Step::Open {
                thread: thread.to_string(),
                comment,
                text,
            },
        })
    }
}

/// A thread's side chat waiting for the page's session: the thread, and the comment to send once it opens.
pub type Waiting = (String, String, String);

/// What a side chat forks from on a page no session on this computer made: one session started for the page, the
/// first time a thread needs it. Threads that need it while it starts wait for it.
#[derive(Debug, Default)]
pub struct PageSession {
    id: Option<String>,
    starting: bool,
    waiting: Vec<Waiting>,
}

/// What a thread that needs the page's session does.
#[derive(Debug, PartialEq, Eq)]
pub enum Need {
    /// Fork from this session.
    Ready(String),
    /// Start the session; the thread waits for it.
    Start,
    /// The session is starting; the thread waits for it.
    Wait,
}

impl PageSession {
    /// The session this computer keeps for the page, if any.
    pub fn known(id: Option<String>) -> Self {
        Self { id, ..Self::default() }
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// `thread` needs the session to fork its side chat from, for comment `comment` (`text`).
    pub fn need(&mut self, thread: String, comment: String, text: String) -> Need {
        if let Some(id) = &self.id {
            return Need::Ready(id.clone());
        }
        self.waiting.push((thread, comment, text));
        if std::mem::replace(&mut self.starting, true) {
            Need::Wait
        } else {
            Need::Start
        }
    }

    /// The session started as `id`: the threads that waited for it.
    pub fn started(&mut self, id: String) -> Vec<Waiting> {
        self.id = Some(id);
        self.starting = false;
        std::mem::take(&mut self.waiting)
    }

    /// The session did not start: the threads that waited for it. The next thread tries again.
    pub fn not_started(&mut self) -> Vec<Waiting> {
        self.starting = false;
        std::mem::take(&mut self.waiting)
    }

    /// The session is gone (deleted, or in another store): the next thread starts another.
    pub fn forget(&mut self) {
        self.id = None;
    }
}

#[cfg(test)]
#[path = "page_comment_nexus_tests.rs"]
mod tests;
