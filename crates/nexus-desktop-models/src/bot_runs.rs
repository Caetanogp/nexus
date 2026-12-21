//! A bot's History tab: every time the bot woke, newest first, 20 to a page. No view and no Gateway: [`History`] is the
//! paging state, and the plain functions under it give each row's words. `bots_history.rs` makes the calls.
//!
//! Gateway answers `GET /v1/bots/{id}/runs` newest first. A Gateway that pages by cursor sends `nextBefore`: Older
//! then asks for the next 20 `before` it, and Newer goes back through pages already held. An older Gateway leaves it
//! out and answers at most [`RUNS_MAX`] runs: History then reads that many once and pages them here, and the last of
//! those pages says older runs are not shown ([`History::capped`]).
//!
//! Only page 1 follows new runs. A refresh puts the newest runs on top of those held, so a later page never shifts
//! under the pointer.

use chrono::{DateTime, Local, TimeZone};
use nexus_client::bot_sessions::{CardRole, CardSession, RunCard, RunReason, RunReasonCode, RunSource};
use nexus_client::bots::{BotRunPage, BotRunStatus, RUNS_MAX};

use crate::bot_run_stops::not_started;
use nexus_desktop_services::model::epoch_ms;
use nexus_desktop_ui::format::usd_flat;

/// Runs on one page.
pub const PAGE: usize = 20;

/// How Gateway pages, as its first answer showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paging {
    /// No answer yet.
    Unknown,
    /// It sends `nextBefore`: 20 at a time.
    Cursor,
    /// It does not: the newest [`RUNS_MAX`] at most, paged here.
    Local,
}

/// One read to ask Gateway for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub limit: u32,
    pub before: Option<String>,
}

/// Where the reading stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Reading {
    /// Nothing on its way.
    #[default]
    Idle,
    /// The first page, or an older one, is on its way.
    Loading,
    /// The first read failed (nothing to show), or Older did (the page stays): the line to show.
    Failed(String),
}

/// One bot's History.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    /// Every run held, newest first.
    runs: Vec<RunCard>,
    /// The page shown, from 0.
    page: usize,
    paging: Paging,
    /// Cursor paging: where the runs after the last held start; None when there are no more.
    next: Option<String>,
    /// Local paging: the most Gateway gives was read, so there is nothing more to ask for.
    all_read: bool,
    /// Local paging: that read was full, so older runs may exist that Gateway does not send.
    capped: bool,
    /// The first answer came.
    read: bool,
    reading: Reading,
}

impl Default for History {
    fn default() -> Self {
        Self {
            runs: Vec::new(),
            page: 0,
            paging: Paging::Unknown,
            next: None,
            all_read: false,
            capped: false,
            read: false,
            reading: Reading::Idle,
        }
    }
}

impl History {
    /// The first read, and each refresh of page 1.
    pub fn head_ask() -> Ask {
        Ask {
            limit: PAGE as u32,
            before: None,
        }
    }

    /// The first answer came: the list can show.
    pub fn read(&self) -> bool {
        self.read
    }

    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    pub fn paging(&self) -> Paging {
        self.paging
    }

    /// The page shown, from 0.
    pub fn page(&self) -> usize {
        self.page
    }

    /// The runs of the page shown, newest first.
    pub fn shown(&self) -> &[RunCard] {
        let from = (self.page * PAGE).min(self.runs.len());
        let to = ((self.page + 1) * PAGE).min(self.runs.len());
        &self.runs[from..to]
    }

    /// "21–40": the runs the page shows, counted from the newest. None on an empty page.
    pub fn range(&self) -> Option<String> {
        let shown = self.shown().len();
        (shown > 0).then(|| {
            let from = self.page * PAGE + 1;
            format!("{from}–{}", from + shown - 1)
        })
    }

    /// Newer can go back a page.
    pub fn can_newer(&self) -> bool {
        self.page > 0
    }

    /// Older can show another page, held or still to read.
    pub fn can_older(&self) -> bool {
        (self.page + 1) * PAGE < self.runs.len() || self.more()
    }

    /// The last page of what an older Gateway sends: older runs may exist, and this page says they don't show.
    pub fn capped(&self) -> bool {
        self.paging == Paging::Local && self.capped && !self.can_older()
    }

    /// Page 1 shows: it follows new runs.
    pub fn live(&self) -> bool {
        self.read && self.page == 0
    }

    /// Gateway has runs that are not held yet.
    fn more(&self) -> bool {
        match self.paging {
            Paging::Unknown => false,
            Paging::Cursor => self.next.is_some(),
            Paging::Local => !self.all_read && self.runs.len() >= PAGE,
        }
    }

    /// The first read starts.
    pub fn start(&mut self) {
        if !self.read {
            self.reading = Reading::Loading;
        }
    }

    /// Show the page before. False on page 1.
    pub fn newer(&mut self) -> bool {
        if !self.can_newer() {
            return false;
        }
        self.page -= 1;
        if self.reading != Reading::Loading {
            self.reading = Reading::Idle;
        }
        true
    }

    /// Show the page after: at once when it is held (None), or after the read it returns. None and no move when there
    /// is no older page, or a read is on its way.
    pub fn older(&mut self) -> Option<Ask> {
        if !self.can_older() || self.reading == Reading::Loading {
            return None;
        }
        let held = self.runs.len();
        let next_full = (self.page + 2) * PAGE <= held;
        if next_full || ((self.page + 1) * PAGE < held && !self.more()) {
            self.page += 1;
            self.reading = Reading::Idle;
            return None;
        }
        self.reading = Reading::Loading;
        Some(match self.paging {
            Paging::Cursor => Ask {
                limit: PAGE as u32,
                before: self.next.clone(),
            },
            _ => Ask {
                limit: RUNS_MAX,
                before: None,
            },
        })
    }

    /// The answer to [`History::head_ask`]: the newest runs go on top of those held. The first answer also says how
    /// Gateway pages.
    pub fn take_head(&mut self, answer: BotRunPage) {
        if !self.read {
            self.read = true;
            self.paging = if answer.cursor { Paging::Cursor } else { Paging::Local };
            self.next = answer.next_before;
            self.runs = answer.runs;
            if self.reading == Reading::Loading {
                self.reading = Reading::Idle;
            }
            return;
        }
        let joined = answer
            .runs
            .last()
            .and_then(|last| self.runs.iter().position(|held| held.run.id == last.run.id));
        match joined {
            Some(at) => {
                let tail: Vec<RunCard> = self.runs.split_off(at + 1);
                self.runs = answer.runs;
                self.runs.extend(tail);
            }
            // More new runs than a page, or none held: what was held no longer follows on.
            None => {
                let whole = answer.runs.len() < PAGE;
                self.runs = answer.runs;
                self.next = answer.next_before.filter(|_| !whole);
                self.all_read = whole;
                self.capped = false;
                self.page = 0;
            }
        }
    }

    /// The answer to the ask [`History::older`] returned: the page after shows.
    pub fn take_older(&mut self, answer: BotRunPage) {
        match self.paging {
            Paging::Cursor => {
                let held: std::collections::HashSet<String> =
                    self.runs.iter().map(|card| card.run.id.clone()).collect();
                self.runs
                    .extend(answer.runs.into_iter().filter(|card| !held.contains(&card.run.id)));
                self.next = answer.next_before;
            }
            _ => {
                self.capped = answer.runs.len() >= RUNS_MAX as usize;
                self.all_read = true;
                self.runs = answer.runs;
            }
        }
        self.reading = Reading::Idle;
        if (self.page + 1) * PAGE < self.runs.len() {
            self.page += 1;
        }
    }

    /// A read failed. The first read shows the line in place of the list; a failed refresh keeps the list as it was.
    pub fn fail(&mut self, line: String, refresh: bool) {
        if !refresh {
            self.reading = Reading::Failed(line);
        }
    }
}

/// The runs of `shown` that are not in `seen`: they just came in at the top, and slide in. None on a first draw.
pub fn arrivals<'a>(seen: &[String], shown: &'a [RunCard]) -> Vec<&'a str> {
    if seen.is_empty() {
        return Vec::new();
    }
    shown
        .iter()
        .map(|card| card.run.id.as_str())
        .filter(|id| !seen.iter().any(|seen| seen == id))
        .collect()
}

// ---------- a row's words ----------

/// The status mark at the start of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Running,
    Done,
    Failed,
    Queued,
    NeedsYou,
    Cancelled,
    Expired,
}

/// A row's mark, and its name on hover.
pub fn mark(status: BotRunStatus) -> (Mark, &'static str) {
    match status {
        BotRunStatus::Running => (Mark::Running, "Running"),
        BotRunStatus::Failed => (Mark::Failed, "Failed"),
        BotRunStatus::Queued => (Mark::Queued, "Waiting to start"),
        BotRunStatus::NeedsDecision => (Mark::NeedsYou, "Needs you"),
        BotRunStatus::Cancelled => (Mark::Cancelled, "Cancelled"),
        BotRunStatus::Expired => (Mark::Expired, "Expired"),
        BotRunStatus::Done | BotRunStatus::Unknown => (Mark::Done, "Done"),
    }
}

/// When a run was queued, as a row says it: "Today, 09:00", "Yesterday, 18:21", "Tue 16 Dec, 17:12", with the year
/// when it is not this one. Empty when the time does not read.
pub fn when<Tz: TimeZone>(queued_at: &str, now: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(at) = at(queued_at, &now.timezone()) else {
        return String::new();
    };
    let (day, today) = (at.date_naive(), now.date_naive());
    let time = at.format("%H:%M");
    match (today - day).num_days() {
        0 => format!("Today, {time}"),
        1 => format!("Yesterday, {time}"),
        _ if chrono::Datelike::year(&day) == chrono::Datelike::year(&today) => {
            format!("{}, {time}", at.format("%a %-d %b"))
        }
        _ => format!("{}, {time}", at.format("%a %-d %b %Y")),
    }
}

/// The exact time, for a hover: "Tue 16 Dec 2026, 17:12:05".
pub fn exact(time: &str) -> String {
    at(time, &Local)
        .map(|at| at.format("%a %-d %b %Y, %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// A time of day with seconds, for the details' meta line: "11:02:01".
pub fn clock(time: &str) -> Option<String> {
    at(time, &Local).map(|at| at.format("%H:%M:%S").to_string())
}

fn at<Tz: TimeZone>(time: &str, zone: &Tz) -> Option<DateTime<Tz>> {
    DateTime::from_timestamp_millis(epoch_ms(time)?).map(|at| at.with_timezone(zone))
}

/// What woke a run: the icon, the row's short words, and the details' full line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WokeBy {
    pub icon: WokeIcon,
    pub short: String,
    pub full: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WokeIcon {
    Schedule,
    Github,
    Chat,
    Bot,
    RunNow,
    /// Slack, Linear, a webhook, or a source this app does not know.
    Event,
}

/// What woke `card`'s run. `trigger` is the title of the trigger it names (`bot_trigger_rows::title`), when the bot's
/// triggers were read and it is still there.
///
/// Gateway starts a run for a chat message by the same rules as Run now, so such a run may say `manual`, or no
/// source. It names no trigger and carries the message or its chat (`botSessionId`), and reads as that message. A run
/// from a Gateway that sends no `source` otherwise reads as its trigger's, or Run now.
pub fn woke_by(card: &RunCard, trigger: Option<&str>) -> WokeBy {
    let message = card.message.as_deref().map(str::trim).filter(|text| !text.is_empty());
    let quoted = message.map(|text| format!("“{text}”"));
    let chat = card.run.trigger_id.is_none()
        && (message.is_some() || card.bot_session_id.as_deref().is_some_and(|id| !id.is_empty()));
    let source = match card.source {
        None | Some(RunSource::Manual) if chat => RunSource::Chat,
        Some(source) => source,
        None if card.run.trigger_id.is_some() => RunSource::Unknown,
        None => RunSource::Manual,
    };
    let named = |fallback: &str| trigger.map(String::from).unwrap_or_else(|| fallback.into());
    let (icon, short, full) = match source {
        RunSource::Time => {
            let short = named("Schedule");
            (WokeIcon::Schedule, short.clone(), format!("Schedule · {short}"))
        }
        RunSource::Github => {
            let short = message.map(String::from).unwrap_or_else(|| named("A GitHub event"));
            (WokeIcon::Github, short.clone(), format!("GitHub · {short}"))
        }
        RunSource::Mention | RunSource::Chat => {
            let short = quoted.clone().unwrap_or_else(|| "A message".into());
            (WokeIcon::Chat, short.clone(), format!("Message · {short}"))
        }
        RunSource::Bot => {
            let short = "Message from another bot".to_string();
            let full = match &quoted {
                Some(text) => format!("{short} · {text}"),
                None => short.clone(),
            };
            (WokeIcon::Bot, short, full)
        }
        RunSource::Manual => (WokeIcon::RunNow, "Run now".into(), "Run now, by hand".into()),
        RunSource::Slack | RunSource::Linear | RunSource::Webhook | RunSource::Unknown => {
            let short = trigger
                .map(String::from)
                .or_else(|| message.map(String::from))
                .unwrap_or_else(|| "A trigger".into());
            (WokeIcon::Event, short.clone(), short)
        }
    };
    WokeBy { icon, short, full }
}

/// How a run's outcome reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Faint,
    /// It waits for the person.
    Strong,
    /// It failed: the error colour.
    Error,
}

/// A row's outcome: what the run did, why it failed or waits, or that it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub tone: Tone,
    /// The details call it "Why" rather than "Outcome".
    pub why: bool,
}

/// What `card`'s run did, or why it failed or waits.
pub fn outcome(card: &RunCard) -> Outcome {
    let run = &card.run;
    let line = run
        .outcome_line
        .as_deref()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let reason = card.reason.as_ref().and_then(reason_words);
    let say = |text: &str, tone, why| Outcome {
        text: text.into(),
        tone,
        why,
    };
    let ended = matches!(run.status, BotRunStatus::Failed | BotRunStatus::Expired);
    if let Some((title, detail)) = not_started(card).filter(|_| ended) {
        let tone = if run.status == BotRunStatus::Failed {
            Tone::Error
        } else {
            Tone::Faint
        };
        return say(&format!("{title}. {detail}"), tone, true);
    }
    match run.status {
        BotRunStatus::Running => say("Working…", Tone::Faint, false),
        BotRunStatus::Queued => match reason {
            Some(reason) => say(reason.as_str(), Tone::Faint, true),
            None => say("Waiting to start", Tone::Faint, false),
        },
        BotRunStatus::Failed => match reason.as_deref().or(line) {
            Some(text) => say(text, Tone::Error, true),
            None => say("It stopped before it could answer", Tone::Error, true),
        },
        BotRunStatus::NeedsDecision => say(line.unwrap_or("Needs your decision"), Tone::Strong, false),
        // It started, then stopped answering until its lease ran out.
        BotRunStatus::Expired => say(line.unwrap_or("It stopped before it finished"), Tone::Faint, true),
        BotRunStatus::Cancelled => say(line.unwrap_or("Cancelled"), Tone::Faint, false),
        BotRunStatus::Done | BotRunStatus::Unknown => match line {
            Some(line) => say(line, Tone::Plain, false),
            None => say("Done", Tone::Faint, false),
        },
    }
}

/// What Gateway's reason on a card says, as the chat says it (`bots_run_state`).
fn reason_words(reason: &RunReason) -> Option<String> {
    Some(
        match reason.code {
            RunReasonCode::WaitingForComputer => "Waiting for your computer",
            RunReasonCode::NoPlan => "Connect your Claude plan to start this",
            RunReasonCode::PlanUsedUp => "Your Claude plan is used up",
            RunReasonCode::BudgetLimit => "You've reached your monthly limit",
            RunReasonCode::CloudUnavailable => "Cloud machines aren't available right now",
            RunReasonCode::StartFailed => "It did not start",
            RunReasonCode::Unknown => return None,
        }
        .into(),
    )
}

/// How long a run took: from its start to its end, or to `now_ms` while it runs. "—" before it starts.
pub fn took(card: &RunCard, now_ms: i64) -> String {
    let run = &card.run;
    let Some(started) = run.started_at.as_deref().and_then(epoch_ms) else {
        return "—".into();
    };
    let ended = match run.ended_at.as_deref().and_then(epoch_ms) {
        Some(ended) => ended,
        None if run.status == BotRunStatus::Running => now_ms,
        None => return "—".into(),
    };
    span((ended - started).max(0))
}

/// "40 s", "3 min", "1 h 5 min".
fn span(ms: i64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ if seconds / 60 % 60 == 0 => format!("{} h", seconds / 3600),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

/// What a run cost: "$0.09", "<$0.01" for less than a cent, "—" for nothing.
pub fn cost(spend_micros: u64) -> String {
    match spend_micros {
        0 => "—".into(),
        1..10_000 => "<$0.01".into(),
        micros => usd_flat(micros as f64 / 1e6),
    }
}

/// The details' last line: "Queued 11:02:01 · Started 11:02:06 · Ended 11:04:12 · Attempt 1 · $0.09".
pub fn meta(card: &RunCard) -> String {
    let run = &card.run;
    let mut parts = Vec::new();
    let mut time = |label: &str, at: Option<&str>| {
        if let Some(clock) = at.and_then(clock) {
            parts.push(format!("{label} {clock}"));
        }
    };
    time("Queued", Some(&run.queued_at));
    time("Started", run.started_at.as_deref());
    time("Ended", run.ended_at.as_deref());
    parts.push(format!("Attempt {}", run.attempt.max(1)));
    if run.spend_micros > 0 {
        parts.push(cost(run.spend_micros));
    }
    parts.join(" · ")
}

/// A session's name in the details: "Run", "Run · attempt 2", "Worker 1".
pub fn session_label(sessions: &[CardSession], at: usize) -> String {
    let session = &sessions[at];
    match session.role {
        CardRole::Run => match session.attempt {
            Some(attempt) if attempt > 1 => format!("Run · attempt {attempt}"),
            _ => "Run".into(),
        },
        CardRole::Worker | CardRole::Unknown => {
            let number = sessions[..=at]
                .iter()
                .filter(|other| other.role != CardRole::Run)
                .count();
            format!("Worker {number}")
        }
    }
}

#[cfg(test)]
#[path = "bot_runs_tests.rs"]
mod tests;
