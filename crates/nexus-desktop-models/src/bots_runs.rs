//! What each run in a bot's chat did: the events of the run's own cloud session, which the bot page draws with the
//! session transcript's rows. Part of [`Bots`]: the bot page reads its newest runs and the live ones
//! ([`Bots::follow_runs`]); an older run is read when the person asks ([`Bots::read_run`]).
//!
//! The events come from Gateway's stored history, so reading never wakes the run's machine. Gateway shows a session
//! only to the person it belongs to. A run with no session the person may read (a company bot's, one on a computer, or
//! one whose history is off) is [`RunLog::Closed`], with the reason the app can tell: its card then says what Gateway's
//! run says.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AsyncApp, Context, WeakEntity};
use nexus_client::bot_sessions::{CardRole, RunCard};
use nexus_client::bots::BotRunStatus;
use nexus_client::{Error, agent_routes, sessions};
use nexus_cloud::desktop::history::{HistoryPage, MAX_PAGE, Page};
use nexus_desktop_services::gateway_call::Verb;
use nexus_workbench::event::{TurnStatus, WbEvent};

use super::chat::{FOLLOW_EVERY, live};
use super::{Bots, BotsEvent, BotsGateway, Call, Load, WriteState};

/// How many of a chat's newest runs are read when it opens.
pub const READ_AT_OPEN: usize = 10;

/// How often a run that ended is read again for its last events, which its machine may still be sending.
const LATE_READS: usize = 3;

/// One event of a run: its number, its time (ms since 1970), and the event. None for one Gateway did not keep.
pub type RunEvent = (i64, i64, Option<WbEvent>);

/// What was read of a run.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum RunLog {
    /// Not asked for.
    #[default]
    Unread,
    Reading,
    Read(RunEvents),
    /// The read of an ended run failed. Only the person asks again: a chat that did it by itself would ask without a
    /// pause while Gateway is away.
    Failed,
    /// The person cannot read this run's session, or it kept no history.
    Closed(Closed),
}

/// Why a run's steps cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Closed {
    /// Gateway refused the session: it is another's (a company bot's run), on a computer, or gone. Gateway does not say
    /// which.
    Refused,
    /// The session is the person's, but its machine keeps no history.
    HistoryOff,
}

impl RunLog {
    pub fn events(&self) -> &[RunEvent] {
        match self {
            RunLog::Read(read) => &read.events,
            _ => &[],
        }
    }

    /// Whether the person ended the run's turn.
    pub fn stopped(&self) -> bool {
        matches!(
            self.events().last(),
            Some((
                _,
                _,
                Some(WbEvent::TurnEnd {
                    status: TurnStatus::Interrupted,
                    ..
                })
            ))
        )
    }
}

/// A run's session and its events, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunEvents {
    pub session: String,
    /// Its agent started: the session has a thread.
    pub started: bool,
    pub events: Vec<RunEvent>,
}

/// The session of `card`'s newest attempt.
pub fn run_session(card: &RunCard) -> Option<&str> {
    card.sessions
        .iter()
        .filter(|session| session.role == CardRole::Run)
        .max_by_key(|session| session.attempt)
        .map(|session| session.id.as_str())
}

/// Whether `card`'s run can be stopped: it works, and its agent started. Before that, Gateway would end the session
/// and then start the run again.
pub fn can_stop(card: &RunCard, log: &RunLog) -> bool {
    card.run.status == BotRunStatus::Running
        && matches!(log, RunLog::Read(read) if read.started && Some(read.session.as_str()) == run_session(card))
}

/// What one read of a run's session found.
enum Found {
    Page(HistoryPage),
    /// Its agent did not start yet.
    Starting,
    Closed(Closed),
    Failed,
}

/// Whether Gateway refused the session itself, so asking again changes nothing.
fn refused(error: &Error) -> bool {
    matches!(error, Error::Core(error) if matches!(error.status, 403..=405))
}

/// Where a session's history is: its machine and its thread.
type Place = (String, String);

/// The events of session `session` after event `after`, a page of them. `place` is asked for once.
async fn read(gateway: &Rc<dyn BotsGateway>, session: &str, place: &mut Option<Place>, after: i64) -> Found {
    if place.is_none() {
        let known = match gateway.read(agent_routes::session(session)).await {
            Ok(answer) => sessions::session_of(answer),
            Err(error) => Err(error),
        };
        match known {
            Ok(known) => *place = known.machine_id().map(String::from).zip(known.thread_id.clone()),
            Err(error) if refused(&error) => return Found::Closed(Closed::Refused),
            Err(_) => return Found::Failed,
        }
    }
    // The machine or the agent is still starting: there is no history to ask for yet.
    let Some((machine, thread)) = place else {
        return Found::Starting;
    };
    let path = format!(
        "{}?{}",
        agent_routes::cloud_history_events(machine, thread),
        Page::After(after).query(MAX_PAGE)
    );
    match gateway.read(path).await {
        Ok(answer) => match HistoryPage::from_json(&answer) {
            page if page.enabled => Found::Page(page),
            _ => Found::Closed(Closed::HistoryOff),
        },
        Err(error) if refused(&error) => Found::Closed(Closed::Refused),
        Err(_) => Found::Failed,
    }
}

/// `page`'s events. One this version does not know is left out.
fn events_of(page: HistoryPage) -> impl Iterator<Item = RunEvent> {
    page.events.into_iter().filter_map(|event| {
        let read = match &event.body {
            Some(body) => Some(serde_json::from_str::<WbEvent>(body).ok()?),
            None => None,
        };
        Some((event.seq, event.at, read))
    })
}

/// What the reading of a run does next.
enum Next {
    /// Another page waits.
    Now,
    After(Duration),
    Done,
}

impl Bots {
    /// What was read of run `run`.
    pub fn run_log(&self, run: &str) -> &RunLog {
        self.logs.get(run).unwrap_or(&RunLog::Unread)
    }

    /// Run `run`'s stop, when the person asked for one.
    pub fn stopping(&self, run: &str) -> &WriteState {
        self.stopping.get(run).unwrap_or(&WriteState::Idle)
    }

    /// Read the runs bot `id`'s open chat shows by itself: its newest ones, and each live one until it ends. The bot
    /// page calls it each time the chat changes; a run already read or being read is left as it is.
    pub fn follow_runs(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.chat(id).ready() else {
            return;
        };
        let wanted: Vec<String> = chat
            .cards
            .iter()
            .enumerate()
            .filter(|(at, card)| {
                let other = match self.run_log(&card.run.id) {
                    RunLog::Unread => true,
                    // A new attempt has a session of its own.
                    RunLog::Read(read) => Some(read.session.as_str()) != run_session(card),
                    // A run that works again is followed, with a pause after each read.
                    RunLog::Failed => live(card.run.status),
                    RunLog::Reading | RunLog::Closed(_) => false,
                };
                other && (*at < READ_AT_OPEN || live(card.run.status))
            })
            .map(|(_, card)| card.run.id.clone())
            .collect();
        for run in wanted {
            self.read_run(id, &run, cx);
        }
    }

    /// Read what run `run` in bot `id`'s chat did, and follow it while it is live. A run with no session yet is read
    /// once it has one.
    pub fn read_run(&mut self, id: &str, run: &str, cx: &mut Context<Self>) {
        let call = Call::Run(run.to_string());
        let (Some(gateway), Some(session)) = (self.gateway.clone(), self.session_of_run(id, run)) else {
            return;
        };
        let same = matches!(self.run_log(run), RunLog::Read(read) if read.session == session);
        if same && self.calls.contains_key(&call) {
            return;
        }
        if !same {
            self.logs.insert(run.into(), RunLog::Reading);
        }
        let (id, run, org) = (id.to_string(), run.to_string(), self.org.clone());
        let task = cx.spawn(async move |this, cx| {
            let (mut late, mut place) = (0, None);
            loop {
                let after = last_seq(&this, &run, cx);
                let found = read(&gateway, &session, &mut place, after).await;
                let next = this
                    .update(cx, |this, cx| {
                        if this.org != org {
                            return Next::Done;
                        }
                        let next = this.take(&id, &run, &session, found, &mut late);
                        if matches!(next, Next::Done) {
                            this.calls.remove(&Call::Run(run.clone()));
                        }
                        cx.emit(BotsEvent::Chat(id.clone()));
                        cx.notify();
                        next
                    })
                    .unwrap_or(Next::Done);
                match next {
                    Next::Now => {}
                    Next::After(wait) => cx.background_executor().timer(wait).await,
                    Next::Done => return,
                }
            }
        });
        self.calls.insert(call, task);
        cx.notify();
    }

    /// Stop run `run` of bot `id`: its agent ends its turn.
    pub fn stop_run(&mut self, id: &str, run: &str, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let stoppable = self.card(id, run).is_some_and(|card| can_stop(card, self.run_log(run)));
        let Some(session) = self.session_of_run(id, run).filter(|_| stoppable) else {
            return;
        };
        if *self.stopping(run) == WriteState::Sending {
            return;
        }
        self.stopping.insert(run.into(), WriteState::Sending);
        let call = gateway.write_keyed(
            Verb::Post,
            agent_routes::session_stop(&session),
            None,
            uuid::Uuid::new_v4().to_string(),
        );
        let (id, key) = (id.to_string(), run.to_string());
        self.call(Call::Stop(key.clone()), call, cx, move |this, answer, cx| {
            // A stop Gateway took stays "sending" until the run ends: the chat follows the run meanwhile.
            if let Err(line) = answer {
                this.stopping.insert(key, WriteState::Failed(line));
            }
            cx.emit(BotsEvent::Chat(id));
        });
        cx.notify();
    }

    fn card(&self, id: &str, run: &str) -> Option<&RunCard> {
        match self.chat(id) {
            Load::Ready(chat) => chat.cards.iter().find(|card| card.run.id == run),
            _ => None,
        }
    }

    fn session_of_run(&self, id: &str, run: &str) -> Option<String> {
        self.card(id, run).and_then(run_session).map(str::to_string)
    }

    /// Put what a read `found` in run `run`'s log, and say when to read next.
    fn take(&mut self, id: &str, run: &str, session: &str, found: Found, late: &mut usize) -> Next {
        // A newer attempt took over: the chat reads that one.
        if self.session_of_run(id, run).as_deref() != Some(session) {
            self.logs.remove(run);
            return Next::Done;
        }
        let running = self.card(id, run).is_some_and(|card| live(card.run.status));
        let log = self.logs.entry(run.into()).or_default();
        let (started, page) = match found {
            Found::Closed(why) => {
                *log = RunLog::Closed(why);
                return Next::Done;
            }
            Found::Failed if running => return Next::After(FOLLOW_EVERY),
            Found::Failed => {
                if *log == RunLog::Reading {
                    *log = RunLog::Failed;
                }
                return Next::Done;
            }
            Found::Starting => (false, HistoryPage::default()),
            Found::Page(page) => (true, page),
        };
        if !matches!(log, RunLog::Read(read) if read.session == session) {
            *log = RunLog::Read(RunEvents {
                session: session.into(),
                ..Default::default()
            });
        }
        let RunLog::Read(read) = log else {
            return Next::Done;
        };
        let more = page.more_after();
        let last = read.events.last().map_or(0, |event| event.0);
        let held = read.events.len();
        read.started |= started;
        read.events.extend(events_of(page).filter(|event| event.0 > last));
        if more && read.events.len() > held {
            return Next::Now;
        }
        if running {
            return Next::After(FOLLOW_EVERY);
        }
        let ended = matches!(read.events.last(), Some((_, _, Some(WbEvent::TurnEnd { .. }))));
        if ended || *late >= LATE_READS {
            return Next::Done;
        }
        *late += 1;
        Next::After(FOLLOW_EVERY)
    }
}

/// The last event held of run `run`.
fn last_seq(bots: &WeakEntity<Bots>, run: &str, cx: &mut AsyncApp) -> i64 {
    bots.read_with(cx, |bots, _| {
        bots.run_log(run).events().last().map_or(0, |event| event.0)
    })
    .unwrap_or_default()
}
