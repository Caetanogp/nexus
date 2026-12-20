//! The bots of the organization a window shows: the list, each bot's runs and memory, and the New bot form's send.
//! State with no view. The sidebar and the bot page read it; they never call Gateway for bots themselves.
//!
//! The app makes one [`Bots`] per window only while the bots UI is on (`config::bots_enabled`, `NEXUS_UI_BOTS`), and
//! follows the window's account with it: [`Bots::enter`] on an account read that has bots on
//! ([`shown`](super::bots_rows::shown)), [`Bots::leave`] on one that has them off and on every way out. With the flag
//! off there is no model and nothing reads bots.
//!
//! For the screens:
//!
//! - Sidebar: [`Bots::sidebar`] (Nexus pinned, the other bots by name), [`Bots::status`] for each row's dot.
//! - Bot page, Overview: [`Bots::bot`], [`Bots::status`], [`Bots::runs`] after [`Bots::load_runs`];
//!   [`Bots::set_paused`] for Pause and Resume.
//! - A bot's "…" menu, in its row and its page's head: the rows from `bots_menu::offer`; [`Bots::rename`] and
//!   [`Bots::delete`] (`bots_edit.rs`).
//! - Bot page, Chat: [`Bots::chat`] after [`Bots::open_chat`]; [`Bots::send`] and [`Bots::sending`] for the box
//!   (`bots_chat.rs`), and [`compose::composing`] for what the box can do now. What each run did: [`Bots::run_log`]
//!   after [`Bots::follow_runs`] or [`Bots::read_run`], and [`Bots::stop_run`] (`bots_runs.rs`). Where each message
//!   stands: `bots_run_state::stand`. A waiting message: [`Bots::take_back`] (`bots_queue.rs`).
//! - Bot page, Overview's When it runs: [`Bots::triggers`] after [`Bots::load_triggers`]; [`Bots::set_trigger_enabled`],
//!   [`Bots::save_trigger`] and [`Bots::delete_trigger`], with [`Bots::trigger_write`] for their state
//!   (`bots_trigger_store.rs`).
//! - The trigger form's Slack channels and Linear teams: [`Bots::slack_channels`] after [`Bots::load_slack_channels`],
//!   [`Bots::linear_teams`] after [`Bots::load_linear_teams`] (`bots_connector_reads.rs`).
//! - Bot page, Chat's model chip: [`Bots::pick_model`], [`Bots::picking`] for a refusal, and [`Bots::model_marks`]
//!   for where the chat marks a change (`bots_model_pick.rs`).
//! - Bot page, History: [`Bots::history`] while the tab holds the watch from [`Bots::watch_history`];
//!   [`Bots::history_older`] and [`Bots::history_newer`] turn pages (`bots_history.rs`).
//! - Bot page, memory timeline: [`Bots::memory`] after [`Bots::load_memory`].
//! - Bot page, Overview's Project memory: [`Bots::memory_grants`] after [`Bots::load_memory_grants`]
//!   (`bots_memory_grants.rs`).
//! - New bot form: the view keeps a [`NewBot`](super::bots_rows::NewBot) draft and calls [`Bots::create`].
//!   While it sends, [`Bots::creating`] is [`WriteState::Sending`]. It ends with [`BotsEvent::Created`] or
//!   [`WriteState::Failed`].
//!
//! Each read is a [`Load`]: a refresh keeps what was read, and a failure shows only when nothing was. A view
//! subscribes to [`BotsEvent`] for what it does beyond a redraw, and observes the entity to redraw. Answers for an
//! organization left meanwhile are dropped. Sections that group bots in the sidebar are the view's own; they are not
//! in the `Bot` type.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{Context, EventEmitter, Task};
use nexus_client::bot_triggers::{self, BotTrigger, BotTriggerRequest};
use nexus_client::bots::{self, Bot, BotMemoryItem, BotRun};
use nexus_desktop_services::gateway_call::{DetailedRequest, Verb};
use serde_json::Value;

use super::bots_rows::{NewBot, NewBotError, Sidebar, Status, sidebar, status};

#[path = "bots_chat.rs"]
pub mod chat;
#[path = "bots_compose.rs"]
pub mod compose;
#[path = "bots_queue.rs"]
mod queue;
#[path = "bots_runs.rs"]
pub mod runs;
pub use chat::Chat;

#[path = "bots_connector_reads.rs"]
mod connector_reads;
#[path = "bots_edit.rs"]
mod edit;
#[path = "bots_history.rs"]
pub mod history;
#[path = "bots_memory_grants.rs"]
mod memory_grants;
#[path = "bots_model_pick.rs"]
pub mod model_pick;
#[path = "bots_trigger_store.rs"]
mod trigger_store;

/// The Gateway calls the bots model makes, for the account it reads. Paths come from `nexus_client::bots`. The
/// window's account Gateway answers them; tests use a fake.
pub trait BotsGateway {
    /// A `GET`.
    fn read(&self, path: String) -> DetailedRequest;
    /// A write with the caller's `Idempotency-Key`, which a retry sends again.
    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, key: String) -> DetailedRequest;
}

/// One read's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Load<T> {
    /// Not asked for yet.
    #[default]
    Idle,
    /// The first read is on its way.
    Loading,
    /// The last good read. A refresh keeps it on screen, and a failed refresh keeps it too.
    Ready(T),
    /// The first read failed, with the line to show.
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            _ => None,
        }
    }

    fn start(&mut self) {
        if !matches!(self, Load::Ready(_)) {
            *self = Load::Loading;
        }
    }

    fn finish(&mut self, answer: Result<T, String>) {
        match answer {
            Ok(value) => *self = Load::Ready(value),
            Err(error) if !matches!(self, Load::Ready(_)) => *self = Load::Failed(error),
            Err(_) => {}
        }
    }
}

/// The New bot form's send, or a pause or resume.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum WriteState {
    #[default]
    Idle,
    Sending,
    /// The line to show under the form or the button.
    Failed(String),
}

/// What changed, beyond a redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotsEvent {
    /// Another organization, or none: a view drops the bot it shows and closes the New bot form.
    Reset,
    /// The list was read (or failed).
    Listed,
    /// Bot `id`'s runs were read (or failed).
    Runs(String),
    /// Bot `id`'s memory was read (or failed).
    Memory(String),
    /// The New bot form made bot `id`; it is in the list. The form closes and the bot's page opens.
    Created(String),
    /// Bot `id` was paused, resumed or renamed, or the change failed ([`Bots::toggling`], [`Bots::renaming`]).
    Updated(String),
    /// Bot `id`, named `name`, was deleted and left the list. A view that shows it moves on.
    Deleted { id: String, name: String },
    /// Bot `id`'s delete failed, with the line to show. The bot stays in the list.
    DeleteFailed { id: String, error: String },
    /// Bot `id`'s chat was read, or a message to it was sent or failed ([`Bots::chat`], [`Bots::sending`]).
    Chat(String),
    /// A waiting message to bot `id` was taken back ([`Bots::take_back`]). `text` is the message, when the person took
    /// it to edit it.
    TakenBack { id: String, text: Option<String> },
    /// Bot `id`'s triggers were read, or one was saved, turned on or off, or deleted, or that failed
    /// ([`Bots::triggers`], [`Bots::trigger_write`]).
    Triggers(String),
    /// A read through a connector finished, or failed ([`Bots::slack_channels`], [`Bots::linear_teams`]).
    Connectors,
    /// Bot `id`'s History was read, failed, or turned a page ([`Bots::history`]).
    History(String),
    /// Bot `id`'s project memory grants were read, or failed ([`Bots::memory_grants`]).
    MemoryGrants(String),
}

/// What a running call is for. A new call for the same thing replaces the old one, which stops.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Call {
    List,
    Runs(String),
    Memory(String),
    Create,
    Toggle(String),
    Rename(String),
    Delete(String),
    Save(String),
    /// A model, reasoning or speed pick.
    Pick(String),
    Chat(String),
    Send(String),
    /// The wait before a live chat is read again.
    Follow(String),
    /// The reading of run `id`'s session.
    Run(String),
    /// Run `id`'s stop.
    Stop(String),
    /// Run `id`, taken back.
    TakeBack(String),
    Triggers(String),
    TriggerWrite(String),
    SlackChannels,
    LinearTeams,
    /// History's newest runs.
    History(String),
    /// History's older page.
    HistoryOlder(String),
    /// The wait before History's page 1 is read again.
    HistoryFollow(String),
    /// The projects whose memory the bot may use.
    MemoryGrants(String),
}

/// One window's bots for one organization.
#[derive(Default)]
pub struct Bots {
    org: Option<String>,
    gateway: Option<Rc<dyn BotsGateway>>,
    list: Load<Vec<Bot>>,
    runs: HashMap<String, Load<Vec<BotRun>>>,
    memory: HashMap<String, Load<Vec<BotMemoryItem>>>,
    creating: WriteState,
    toggling: HashMap<String, WriteState>,
    renaming: HashMap<String, WriteState>,
    deleting: HashMap<String, WriteState>,
    saving: HashMap<String, WriteState>,
    /// Each bot's last model pick (`bots_model_pick.rs`).
    picking: HashMap<String, WriteState>,
    /// Where each bot's chat marks a change of model settings.
    model_marks: HashMap<String, Vec<model_pick::ModelMark>>,
    chats: HashMap<String, Load<Chat>>,
    sending: HashMap<String, WriteState>,
    /// Gateway has no route that takes a waiting message back.
    keeps_queued: bool,
    /// What was read of each run's session, by run.
    logs: HashMap<String, runs::RunLog>,
    stopping: HashMap<String, WriteState>,
    triggers: HashMap<String, Load<Vec<BotTrigger>>>,
    trigger_writes: HashMap<String, WriteState>,
    /// The bots whose GitHub triggers in the old shape were rewritten already ([`crate::bot_github::upgrade`]).
    upgraded: std::collections::HashSet<String>,
    /// The Slack channels Nexus's Slack connector sees, for the Slack trigger (`bots_connector_reads.rs`).
    slack_channels: Load<Vec<nexus_client::connector_reads::SlackChannel>>,
    /// The Linear teams Nexus's Linear connector sees, for the Linear trigger (`bots_connector_reads.rs`).
    linear_teams: Load<Vec<nexus_client::connector_reads::LinearTeam>>,
    /// Each bot's History tab (`bots_history.rs`), and whether it shows.
    history: HashMap<String, super::bot_runs::History>,
    history_watches: history::Watches,
    /// Each bot's grants on project memory (`bots_memory_grants.rs`). `None` inside: Gateway keeps no grants.
    memory_grants: HashMap<String, Load<Option<Vec<nexus_client::project_memory::BotGrant>>>>,
    calls: HashMap<Call, Task<()>>,
}

impl EventEmitter<BotsEvent> for Bots {}

impl Bots {
    /// The organization shown, while there is one.
    pub fn org(&self) -> Option<&str> {
        self.org.as_deref()
    }

    pub fn list(&self) -> &Load<Vec<Bot>> {
        &self.list
    }

    /// The sidebar's rows; empty until the list is read.
    pub fn sidebar(&self) -> Sidebar<'_> {
        self.list.ready().map(|list| sidebar(list)).unwrap_or_default()
    }

    pub fn bot(&self, id: &str) -> Option<&Bot> {
        self.list.ready()?.iter().find(|bot| bot.id == id)
    }

    /// Bot `id`'s status, from its newest run once its runs were read.
    pub fn status(&self, id: &str) -> Option<Status> {
        let runs = self.runs.get(id).and_then(Load::ready).map(Vec::as_slice);
        Some(status(self.bot(id)?, runs, nexus_desktop_services::clock::now_ms()))
    }

    /// Bot `id`'s runs, newest first ([`Bots::load_runs`]).
    pub fn runs(&self, id: &str) -> &Load<Vec<BotRun>> {
        self.runs.get(id).unwrap_or(&Load::Idle)
    }

    /// Bot `id`'s memory timeline, in Gateway's order ([`Bots::load_memory`]).
    pub fn memory(&self, id: &str) -> &Load<Vec<BotMemoryItem>> {
        self.memory.get(id).unwrap_or(&Load::Idle)
    }

    pub fn creating(&self) -> &WriteState {
        &self.creating
    }

    /// Bot `id`'s pause or resume.
    pub fn toggling(&self, id: &str) -> &WriteState {
        self.toggling.get(id).unwrap_or(&WriteState::Idle)
    }

    /// The window shows organization `org` through `gateway`. Another organization forgets the last one's bots and
    /// reads its own list; the same one only takes the new gateway.
    pub fn enter(&mut self, org: String, gateway: Rc<dyn BotsGateway>, cx: &mut Context<Self>) {
        self.gateway = Some(gateway);
        if self.org.as_deref() == Some(org.as_str()) {
            return;
        }
        self.reset(Some(org), cx);
        self.refresh(cx);
    }

    /// The window let go of its organization: everything read for it goes, and its calls stop.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.gateway = None;
        if self.org.is_some() {
            self.reset(None, cx);
        }
    }

    fn reset(&mut self, org: Option<String>, cx: &mut Context<Self>) {
        let gateway = self.gateway.take();
        *self = Bots {
            org,
            gateway,
            ..Default::default()
        };
        cx.emit(BotsEvent::Reset);
        cx.notify();
    }

    /// Read the list again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.gateway.as_ref().map(|gateway| gateway.read(bots::BOTS.into())) else {
            return;
        };
        self.list.start();
        self.call(Call::List, request, cx, |this, answer, cx| {
            this.list.finish(answer.map(|value| bots::read_list(&value)));
            // The sidebar's rows show each bot's state, which its newest run tells: read those runs.
            let shown: Vec<String> = this.sidebar().shown().0.iter().map(|bot| bot.id.clone()).collect();
            for id in shown {
                this.load_runs(&id, cx);
            }
            cx.emit(BotsEvent::Listed);
        });
        cx.notify();
    }

    /// Read bot `id`'s newest runs (Gateway's default count).
    pub fn load_runs(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(bots::runs(id, None, None)))
        else {
            return;
        };
        self.runs.entry(id.into()).or_default().start();
        let key = id.to_string();
        self.call(Call::Runs(key.clone()), request, cx, move |this, answer, cx| {
            let runs = answer.map(|value| bots::read_runs(&value));
            this.runs.entry(key.clone()).or_default().finish(runs);
            cx.emit(BotsEvent::Runs(key));
        });
        cx.notify();
    }

    /// Read bot `id`'s memory timeline (Gateway's default view).
    pub fn load_memory(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(bots::memory(id, None, None)))
        else {
            return;
        };
        self.memory.entry(id.into()).or_default().start();
        let key = id.to_string();
        self.call(Call::Memory(key.clone()), request, cx, move |this, answer, cx| {
            let items = answer.map(|value| bots::read_memory(&value));
            this.memory.entry(key.clone()).or_default().finish(items);
            cx.emit(BotsEvent::Memory(key));
        });
        cx.notify();
    }

    /// Send the New bot form. A draft that does not check out fails at once with its line, and nothing is sent.
    pub fn create(&mut self, draft: &NewBot, cx: &mut Context<Self>) -> Result<(), NewBotError> {
        let request = match draft.request() {
            Ok(request) => request,
            Err(error) => {
                self.creating = WriteState::Failed(error.line().into());
                cx.notify();
                return Err(error);
            }
        };
        let Some(gateway) = self.gateway.clone() else {
            return Ok(());
        };
        let body = serde_json::to_value(&request).ok();
        let call = gateway.write_keyed(Verb::Post, bots::BOTS.into(), body, uuid::Uuid::new_v4().to_string());
        self.creating = WriteState::Sending;
        let triggers = draft.triggers.clone();
        let (agent, model) = (request.agent.clone(), request.model.clone());
        self.call_detailed(Call::Create, call, cx, move |this, answer, cx| {
            match answer.map(|value| bots::read_bot(&value)) {
                Ok(Some(bot)) => {
                    this.creating = WriteState::Idle;
                    let id = bot.id.clone();
                    this.put(bot);
                    this.add_triggers(&id, triggers, cx);
                    cx.emit(BotsEvent::Created(id));
                }
                Ok(None) => this.creating = WriteState::Failed("Nexus answered with no bot. Try again.".into()),
                Err(error) => {
                    let line = crate::bots_rows::refusal_line(&error, &agent, model.as_deref());
                    this.creating = WriteState::Failed(line);
                }
            }
        });
        cx.notify();
        Ok(())
    }

    /// Pause bot `id` (`paused`), or resume it. The answered bot replaces it in the list.
    pub fn set_paused(&mut self, id: &str, paused: bool, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let path = if paused { bots::pause(id) } else { bots::resume(id) };
        let call = gateway.write_keyed(Verb::Post, path, None, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.toggling.insert(key.clone(), WriteState::Sending);
        self.call(Call::Toggle(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bots::read_bot(&value)) {
                Ok(Some(bot)) => {
                    this.put(bot);
                    WriteState::Idle
                }
                Ok(None) => WriteState::Failed("Nexus answered with no bot. Try again.".into()),
                Err(error) => WriteState::Failed(error),
            };
            this.toggling.insert(key.clone(), state);
            cx.emit(BotsEvent::Updated(key));
        });
        cx.notify();
    }

    /// Bot `id`'s last settings write: its triggers after New bot, and later edits ([`WriteState::Failed`] has the
    /// line its page shows).
    pub fn saving(&self, id: &str) -> &WriteState {
        self.saving.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Save `triggers` on bot `id`, one call each, in order. The first that fails stops the rest and says which.
    fn add_triggers(&mut self, id: &str, triggers: Vec<BotTriggerRequest>, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        if triggers.is_empty() {
            return;
        }
        let key = id.to_string();
        let path = bot_triggers::triggers(id);
        self.saving.insert(key.clone(), WriteState::Sending);
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut state = WriteState::Idle;
            for trigger in triggers {
                let body = serde_json::to_value(&trigger).ok();
                let sent = gateway
                    .write_keyed(Verb::Post, path.clone(), body, uuid::Uuid::new_v4().to_string())
                    .await;
                if let Err(error) = sent {
                    state = WriteState::Failed(format!(
                        "The bot was made, but a trigger was not saved: {error}. Add it again from Overview."
                    ));
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                this.saving.insert(key.clone(), state);
                cx.emit(BotsEvent::Updated(key));
                cx.notify();
            });
        });
        self.calls.insert(Call::Save(id.to_string()), task);
    }

    /// Put `bot` in the list in place of the one with its id, or add it. No list read yet makes a list of it.
    fn put(&mut self, bot: Bot) {
        match &mut self.list {
            Load::Ready(list) => match list.iter_mut().find(|old| old.id == bot.id) {
                Some(old) => *old = bot,
                None => list.push(bot),
            },
            list => *list = Load::Ready(vec![bot]),
        }
    }

    /// Run `request` as `call`. Its answer lands in `done` unless the organization changed or a newer call of the same
    /// kind replaced it.
    fn call(
        &mut self,
        call: Call,
        request: DetailedRequest,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
    ) {
        self.call_detailed(call, request, cx, move |this, answer, cx| {
            done(this, answer.map_err(|error| error.to_string()), cx)
        });
    }

    /// [`Bots::call`], with Gateway's error as it came, for a caller that reads its status.
    fn call_detailed(
        &mut self,
        call: Call,
        request: DetailedRequest,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, nexus_client::Result<Value>, &mut Context<Self>) + 'static,
    ) {
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                done(this, answer, cx);
                cx.notify();
            });
        });
        self.calls.insert(call, task);
    }
}

#[cfg(test)]
#[path = "bots_tests.rs"]
mod tests;
