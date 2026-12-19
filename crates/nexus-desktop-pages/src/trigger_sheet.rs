//! The trigger form of "When it runs", shared by New bot and a bot's Overview: the kind's head, the kind's own fields,
//! "Ask it to", the form's own check, and Cancel with "Add trigger" (a new one) or "Save" (one it changes). It opens
//! empty for a kind picked in the Add menu ([`add_menu`]), or filled from a trigger to change it.
//!
//! It owns its fields and checks them. A press on its button sends [`TriggerSheetEvent::Submit`] with the trigger as
//! set; its owner saves it (New bot keeps it for Create, the Overview writes it at once and says
//! [`TriggerSheet::set_busy`] while it does). The GitHub repositories it lists come from its owner
//! ([`TriggerSheet::set_offer`]). A Slack trigger picks its channel from the ones Nexus's Slack connector sees
//! ([`Bots::slack_channels`]), read when a Slack form opens, and saves the channel's id: Gateway matches the id the
//! event carries, never the name. A Linear trigger picks its event and, for an issue, its team from the ones Nexus's
//! Linear connector sees ([`Bots::linear_teams`]), read when a Linear form opens.

pub(crate) mod add_menu;
mod linear;
mod render;
pub mod repos;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use nexus_desktop_models::bot_schedule::{RUNS_PER_HOUR, ScheduleDraft};
use nexus_desktop_models::bots::{Bots, BotsEvent};
use nexus_desktop_models::bots_triggers::{AddKind, GithubEvent, LinearEvent, TriggerDraft};

use self::repos::RepoOffer;
use crate::bot_new::select::Selects;
use crate::schedule_editor::ScheduleEditor;

/// What the form asks of its owner.
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerSheetEvent {
    /// "Add trigger" or "Save" with the form checked: the trigger as set.
    Submit(TriggerDraft),
    Cancel,
}

impl EventEmitter<TriggerSheetEvent> for TriggerSheet {}

/// Which of the form's selects has its menu open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetSelect {
    /// A GitHub trigger's repositories.
    Repos,
    /// A Slack trigger's channel.
    Channel,
    /// A Linear trigger's team.
    Team,
}

pub struct TriggerSheet {
    /// Its element ids start with this, such as `new-bot`.
    prefix: &'static str,
    /// Where the Slack channels and Linear teams are read.
    bots: Entity<Bots>,
    kind: AddKind,
    /// It changes a trigger: its button says Save.
    editing: bool,
    /// Its owner is saving what it sent: its button says "Saving…".
    busy: bool,
    /// The time zone a new schedule starts in.
    timezone: String,
    /// The bot's runs an hour: a schedule above it can't be saved.
    cap: usize,
    schedule: Entity<ScheduleEditor>,
    branch: Entity<InputState>,
    prompt: Entity<InputState>,
    event: GithubEvent,
    /// The GitHub repositories picked. Empty: every repository it works in.
    repos: Vec<String>,
    offer: RepoOffer,
    /// The Slack channel picked: its id, empty while none is, and its name.
    channel: String,
    channel_name: String,
    /// The Slack trigger wakes only on @-mentions of the bot.
    mentions: bool,
    linear_event: LinearEvent,
    /// The Linear team picked: its id, empty for every team, and its name.
    team: String,
    team_name: String,
    error: Option<&'static str>,
    open: Option<SheetSelect>,
    _watch: Subscription,
}

impl TriggerSheet {
    /// A closed form whose element ids start with `prefix`, whose new schedules start in `timezone`, that reads the
    /// Slack channels and Linear teams through `bots`.
    pub fn new(
        prefix: &'static str,
        timezone: &str,
        bots: Entity<Bots>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let watch = cx.subscribe(&bots, |_, _, event: &BotsEvent, cx| {
            if matches!(event, BotsEvent::Connectors | BotsEvent::Reset) {
                cx.notify();
            }
        });
        Self {
            prefix,
            bots,
            kind: AddKind::Schedule,
            editing: false,
            busy: false,
            timezone: timezone.to_string(),
            cap: RUNS_PER_HOUR,
            schedule: cx.new(|cx| ScheduleEditor::new(timezone, window, cx)),
            branch: input("Any branch", window, cx),
            prompt: input("What it should do then", window, cx),
            event: GithubEvent::default(),
            repos: Vec::new(),
            offer: RepoOffer::default(),
            channel: String::new(),
            channel_name: String::new(),
            mentions: false,
            linear_event: LinearEvent::default(),
            team: String::new(),
            team_name: String::new(),
            error: None,
            open: None,
            _watch: watch,
        }
    }

    /// The repositories the GitHub trigger offers.
    pub fn set_offer(&mut self, offer: RepoOffer, cx: &mut Context<Self>) {
        self.offer = offer;
        cx.notify();
    }

    /// The bot's runs an hour, which caps a schedule.
    pub fn set_cap(&mut self, cap: usize, cx: &mut Context<Self>) {
        self.cap = cap;
        self.schedule.update(cx, |editor, _| editor.set_cap(cap));
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.notify();
        }
    }

    /// Open empty for `kind`.
    pub fn open_new(&mut self, kind: AddKind, window: &mut Window, cx: &mut Context<Self>) {
        let blank = match TriggerDraft::empty(kind) {
            TriggerDraft::Schedule { prompt, .. } => TriggerDraft::Schedule {
                schedule: ScheduleDraft::new(&self.timezone),
                prompt,
            },
            blank => blank,
        };
        self.fill(&blank, false, window, cx);
    }

    /// Open filled with `draft`; `editing` when saving it changes a trigger.
    pub fn fill(&mut self, draft: &TriggerDraft, editing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let set = |input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        match draft {
            TriggerDraft::Schedule { schedule, .. } => {
                let schedule = schedule.clone();
                self.schedule.update(cx, |editor, cx| editor.set(schedule, window, cx));
            }
            TriggerDraft::Github {
                event, branch, repos, ..
            } => {
                self.event = *event;
                set(&self.branch, branch, window, cx);
                self.repos = repos.clone();
            }
            TriggerDraft::Slack {
                channel,
                name,
                mentions,
                ..
            } => {
                self.channel = channel.clone();
                self.channel_name = name.clone();
                self.mentions = *mentions;
                self.bots.update(cx, |bots, cx| bots.load_slack_channels(cx));
            }
            TriggerDraft::Linear {
                event, team, team_name, ..
            } => {
                self.linear_event = *event;
                self.team = team.clone();
                self.team_name = team_name.clone();
                self.bots.update(cx, |bots, cx| bots.load_linear_teams(cx));
            }
        }
        if !matches!(draft, TriggerDraft::Github { .. }) {
            self.event = GithubEvent::default();
            self.repos.clear();
        }
        if !matches!(draft, TriggerDraft::Slack { .. }) {
            self.channel.clear();
            self.channel_name.clear();
            self.mentions = false;
        }
        if !matches!(draft, TriggerDraft::Linear { .. }) {
            self.linear_event = LinearEvent::default();
            self.team.clear();
            self.team_name.clear();
        }
        set(&self.prompt, draft.prompt(), window, cx);
        self.kind = draft.kind();
        self.editing = editing;
        self.busy = false;
        self.error = None;
        self.open = None;
        self.prompt.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// The form as a trigger draft.
    pub fn draft(&self, cx: &App) -> TriggerDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let prompt = text(&self.prompt);
        match self.kind {
            AddKind::Schedule => TriggerDraft::Schedule {
                schedule: self.schedule.read(cx).draft(cx),
                prompt,
            },
            AddKind::Github => TriggerDraft::Github {
                event: self.event,
                branch: text(&self.branch),
                repos: self.repos.clone(),
                prompt,
            },
            AddKind::Slack => TriggerDraft::Slack {
                channel: self.channel.clone(),
                name: self.channel_name.clone(),
                mentions: self.mentions,
                prompt,
            },
            AddKind::Linear => TriggerDraft::Linear {
                event: self.linear_event,
                team: self.team.clone(),
                team_name: self.team_name.clone(),
                prompt,
            },
        }
    }

    /// Close an open select's menu, as Esc's first step. `false` when none was open.
    pub fn close_select(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.open.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    /// The button: send the trigger when it checks out, else say what to fix.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        match draft.requests_at(&[], self.cap) {
            Ok(_) => {
                self.error = None;
                cx.emit(TriggerSheetEvent::Submit(draft));
            }
            Err(error) => self.error = Some(error.line()),
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.open = None;
        cx.emit(TriggerSheetEvent::Cancel);
        cx.notify();
    }

    /// Pick `repo`, or take it back. Taking back the last one is "Every repository it works in" again.
    fn toggle_repo(&mut self, repo: &str) {
        match self.repos.iter().position(|picked| picked == repo) {
            Some(at) => {
                self.repos.remove(at);
            }
            None => self.repos.push(repo.to_string()),
        }
    }
}

impl Selects for TriggerSheet {
    type Which = SheetSelect;

    fn select_key(which: SheetSelect) -> &'static str {
        match which {
            SheetSelect::Repos => "repos",
            SheetSelect::Channel => "channel",
            SheetSelect::Team => "team",
        }
    }

    fn select_prefix(&self) -> &'static str {
        self.prefix
    }

    fn open_select(&self) -> Option<SheetSelect> {
        self.open
    }

    fn set_open_select(&mut self, which: Option<SheetSelect>) {
        self.open = which;
    }
}
