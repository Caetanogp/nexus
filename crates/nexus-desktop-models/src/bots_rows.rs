//! The plain rules the bots screens draw with: the sidebar's order, a bot's status line, and the New bot form's checks.
//! No state and no Gateway: the [`Bots`](super::bots::Bots) model and the views call these.

use crate::bots_run_state::overdue;
use nexus_client::bot_triggers::BotTriggerRequest;
use nexus_client::bots::{
    Bot, BotAudience, BotEffort, BotOwnerKind, BotPauseReason, BotPays, BotRun, BotRunStatus, BotRunsOn,
    CreateBotRequest,
};

/// Whether the window shows bots for a sign-in: the desktop's `NEXUS_UI_BOTS` is on (`flag`), and bots are on for the
/// sign-in. The client's `NEXUS_BOTS` decides that when it says on or off (`switch`); unset, Gateway's
/// `features.bots` does (`served`). Off, nothing shows and no bot route is called.
pub fn shown(flag: bool, switch: Option<bool>, served: bool) -> bool {
    flag && switch.unwrap_or(served)
}

/// The sidebar's bots: the person's Nexus pinned on top, and the other bots under it by name.
#[derive(Debug, Default, PartialEq)]
pub struct Sidebar<'a> {
    /// None until Gateway lists it (Gateway makes it on first use of `nexus_client::bots::NEXUS`).
    pub nexus: Option<&'a Bot>,
    pub bots: Vec<&'a Bot>,
}

/// The bot rows the sidebar shows before "All bots" takes the rest.
pub const SIDEBAR_ROWS: usize = 6;

/// Nexus first, then the person's own bots, then company bots, each by name (case folded), then by id so equal names
/// keep one order. One flat list: company bots carry a glyph, not a header, until teams exist.
pub fn sidebar(bots: &[Bot]) -> Sidebar<'_> {
    let nexus = bots.iter().find(|bot| bot.is_nexus());
    let mut rest: Vec<&Bot> = bots.iter().filter(|bot| !bot.is_nexus()).collect();
    rest.sort_by(|a, b| {
        let company = |bot: &Bot| bot.owner_kind == BotOwnerKind::Company;
        company(a)
            .cmp(&company(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    Sidebar { nexus, bots: rest }
}

impl Sidebar<'_> {
    /// The rows drawn, and how many more "All bots" counts.
    pub fn shown(&self) -> (&[&Bot], usize) {
        let cut = self.bots.len().min(SIDEBAR_ROWS);
        (&self.bots[..cut], self.bots.len() - cut)
    }
}

/// What a bot is doing, for its sidebar dot and its Overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// On, with no run under way.
    Idle,
    /// A run is going, or its newest one is about to start.
    Running,
    /// Its newest run waits for the owner's decision.
    NeedsDecision,
    /// Its newest run failed.
    Failed,
    /// Paused. [`BotPauseReason::by_hand`] says whether resume can lift it.
    Paused(BotPauseReason),
}

/// The status of `bot`, from its newest run when its runs were read (`runs` is newest first, as Gateway sends it).
/// A pause wins over any run. A queued run that nothing has started for a while is not work under way ([`overdue`]).
pub fn status(bot: &Bot, runs: Option<&[BotRun]>, now_ms: i64) -> Status {
    if bot.paused {
        return Status::Paused(bot.paused_reason.unwrap_or(BotPauseReason::Unknown));
    }
    let runs = runs.unwrap_or_default();
    if runs.iter().any(|run| run.status == BotRunStatus::Running) {
        return Status::Running;
    }
    match runs.first().filter(|run| !overdue(run, now_ms)).map(|run| run.status) {
        Some(BotRunStatus::Queued | BotRunStatus::Running) => Status::Running,
        Some(BotRunStatus::NeedsDecision) => Status::NeedsDecision,
        Some(BotRunStatus::Failed) => Status::Failed,
        _ => Status::Idle,
    }
}

/// What the New bot form holds. The view owns the draft; [`NewBot::request`] checks it and makes the request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewBot {
    pub name: String,
    pub job: String,
    pub owner_kind: BotOwnerKind,
    /// The coding agent its sessions run.
    pub agent: String,
    pub model: Option<String>,
    /// None is the agent's default level.
    pub effort: Option<BotEffort>,
    /// None leaves fast mode to Gateway: off.
    pub fast: Option<bool>,
    pub runs_on: BotRunsOn,
    /// Only for [`BotRunsOn::Byoc`].
    pub runner_id: Option<String>,
    /// None takes Gateway's default: `Plan` for a person, `Credits` for the company.
    pub pays: Option<BotPays>,
    pub projects: Vec<String>,
    /// Its Facets look's key (`nexus_desktop_ui::facet::Look::key`).
    pub avatar: Option<String>,
    /// Who can see it; None takes Gateway's default (project members).
    pub audience: Option<BotAudience>,
    /// When it runs, saved once the bot is made (`POST /v1/bots/{id}/triggers` each). Messaging it always works.
    pub triggers: Vec<BotTriggerRequest>,
}

/// Gateway's code for a model the bot's agent cannot run.
const AGENT_MODEL_MISMATCH: &str = "agent_model_mismatch";

/// The fields an older Gateway does not take on a bot yet, and what the person calls each. Such a Gateway refuses the
/// whole save (400, "unknown field"), so nothing changes.
const NEWER_FIELDS: [(&str, &str); 3] = [("agent", "coding agent"), ("effort", "reasoning"), ("fast", "speed")];

/// The line for a bot save Gateway refused (a model pick, or Create bot). A model the bot's agent cannot run says so
/// plainly, with the agent's name, and so does a field this Gateway does not take yet; any other refusal reads as
/// Gateway said it.
pub fn refusal_line(error: &nexus_client::Error, agent: &str, model: Option<&str>) -> String {
    match error {
        nexus_client::Error::Core(core) if core.code.as_deref() == Some(AGENT_MODEL_MISMATCH) => {
            let agent = match agent.strip_suffix("-code").unwrap_or(agent) {
                "claude" => "Claude Code",
                "codex" => "Codex",
                other => other,
            };
            format!("{agent} can't run {}.", model.unwrap_or("this model"))
        }
        nexus_client::Error::Core(core) if core.status == 400 => NEWER_FIELDS
            .iter()
            .find(|(field, _)| core.message.contains(&format!("unknown field `{field}`")))
            .map_or_else(
                || error.to_string(),
                |(_, words)| format!("Nexus can't change a bot's {words} yet."),
            ),
        _ => error.to_string(),
    }
}

/// Why the New bot form cannot be sent yet. Each names the one field to fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewBotError {
    NoName,
    NoJob,
    NoAgent,
    /// A company bot never pays with a person's plan.
    CompanyOnPlan,
}

impl NewBotError {
    /// The form's inline line.
    pub fn line(self) -> &'static str {
        match self {
            NewBotError::NoName => "Give the bot a name.",
            NewBotError::NoJob => "Say what the bot's job is.",
            NewBotError::NoAgent => "Pick a coding agent.",
            NewBotError::CompanyOnPlan => "A company bot can't use a personal plan.",
        }
    }
}

impl NewBot {
    /// The request to send, with text trimmed and empty text left out, or the first field to fix.
    pub fn request(&self) -> Result<CreateBotRequest, NewBotError> {
        let name = self.name.trim();
        let job = self.job.trim();
        let agent = self.agent.trim();
        if name.is_empty() {
            return Err(NewBotError::NoName);
        }
        if job.is_empty() {
            return Err(NewBotError::NoJob);
        }
        if agent.is_empty() {
            return Err(NewBotError::NoAgent);
        }
        if self.owner_kind == BotOwnerKind::Company && self.pays == Some(BotPays::Plan) {
            return Err(NewBotError::CompanyOnPlan);
        }
        let text = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(String::from)
        };
        Ok(CreateBotRequest {
            name: name.into(),
            job: job.into(),
            owner_kind: self.owner_kind,
            agent: agent.into(),
            runs_on: self.runs_on,
            model: text(&self.model),
            effort: self.effort,
            fast: self.fast,
            runner_id: (self.runs_on == BotRunsOn::Byoc)
                .then(|| text(&self.runner_id))
                .flatten(),
            pays: self.pays,
            projects: self.projects.clone(),
            avatar: text(&self.avatar),
            audience: self.audience,
            ..Default::default()
        })
    }
}
