//! Gateway's bot routes: the bot list, one bot, pause and resume, its runs and its memory, a new bot, and the
//! organization's Bots policy.
//!
//! Each path is named once here, and each answer has a typed shape, as Gateway's contract defines it. A bot is a
//! worker that sticks around: a name, a job, its own memory, a model and an owner. Each person has one `nexus` bot per
//! organization ([`BotKind::Nexus`]); [`NEXUS`] names it in a path.
//!
//! The shapes read leniently: a list item that does not read is dropped, and an enum value this client does not know
//! reads as `Unknown`. So a newer Gateway never fails a whole answer.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bot_sessions::RunCard;
use crate::lenient::{lenient, objects};
use crate::url::{search, segment};

/// `GET`: the bots this person sees in the organization ([`BotList`]). `POST`: make one ([`CreateBotRequest`]),
/// answered with the [`Bot`].
pub const BOTS: &str = "/v1/bots";
/// `GET`: the organization's Bots policy. `PUT`: change it, a field at a time (owners and admins). Gateway answers
/// both with the policy.
pub const POLICY: &str = "/v1/policies/bots";
/// The id that names the person's own Nexus bot in a path. Gateway makes it on first use.
pub const NEXUS: &str = "nexus";
/// The most runs one read returns.
pub const RUNS_MAX: u32 = 100;
/// The most memory items one read returns.
pub const MEMORY_MAX: u32 = 96;

/// The client's bots switch: `nexus bots`, `nexus policy bots` and the bot tools in `nexus_app`. Its name is the one
/// Gateway serves bots behind.
pub const SWITCH: &str = "NEXUS_BOTS";

/// What the switch says ([`SWITCH`]): `on`, `1` or `true` turn bots on, and `off`, `0` or `false` turn them off,
/// whatever Gateway says. Unset (or any other value): None, follow Gateway ([`served`]).
pub fn switch(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "true" => Some(true),
        "off" | "0" | "false" => Some(false),
        _ => None,
    }
}

/// Whether Gateway serves bots, by its whoami answer (`GET /v1/auth/whoami`, or `GET /v1/tenants/me`, which has the
/// same `features`): `features.bots` is `true`. Gateway sends it only with bots on; left out (bots off, or a Gateway
/// older than it), no.
pub fn served(whoami: &Value) -> bool {
    whoami.pointer("/features/bots").and_then(Value::as_bool) == Some(true)
}

/// `GET`: one bot. `PATCH`: change it. `DELETE`: remove it.
pub fn one(id: &str) -> String {
    format!("{BOTS}/{}", segment(id))
}

/// `POST`: pause one bot by hand. Gateway answers with the [`Bot`].
pub fn pause(id: &str) -> String {
    format!("{}/pause", one(id))
}

/// `POST`: resume one bot. Gateway answers with the [`Bot`].
pub fn resume(id: &str) -> String {
    format!("{}/resume", one(id))
}

/// `GET`: one bot's runs, newest first ([`BotRunList`], or [`BotRunPage`] with the cards). `limit` is clamped to
/// 1..=[`RUNS_MAX`]; None takes Gateway's default (20). `before` asks for the runs after that run, as an answer's
/// `nextBefore` names it; a Gateway without cursors ignores it.
pub fn runs(id: &str, limit: Option<u32>, before: Option<&str>) -> String {
    let limit = limit.map(|limit| limit.clamp(1, RUNS_MAX).to_string());
    let before = before.filter(|before| !before.is_empty()).map(String::from);
    format!("{}/runs{}", one(id), search(&[("limit", limit), ("before", before)]))
}

/// `GET`: one bot's memory as a timeline of lines and summaries ([`BotMemoryView`]). `query` searches the log
/// instead. `limit` is clamped to 1..=[`MEMORY_MAX`]; None takes Gateway's default (96).
pub fn memory(id: &str, limit: Option<u32>, query: Option<&str>) -> String {
    let limit = limit.map(|limit| limit.clamp(1, MEMORY_MAX).to_string());
    let query = query.map(str::trim).filter(|query| !query.is_empty()).map(String::from);
    format!("{}/memory{}", one(id), search(&[("limit", limit), ("q", query)]))
}

/// `GET`: the projects whose shared memory the bot may read or write, as grants
/// ([`crate::project_memory::GrantList`]). Only grants on live projects the caller sees are listed.
pub fn memory_grants(id: &str) -> String {
    format!("{}/memory/grants", one(id))
}

/// Read `GET /v1/bots/{id}/memory/grants`. A grant without a project is dropped.
pub fn read_memory_grants(answer: &Value) -> Vec<crate::project_memory::BotGrant> {
    let mut grants = crate::lenient::read::<crate::project_memory::GrantList>(answer).grants;
    grants.retain(|grant| !grant.project_id.is_empty());
    grants
}

/// [`POLICY`] for the organization, or for one of its teams (by slug or id).
pub fn policy(team: Option<&str>) -> String {
    let team = team.map(str::trim).filter(|team| !team.is_empty()).map(String::from);
    format!("{POLICY}{}", search(&[("team", team)]))
}

/// Whether a bot is the person's own Nexus or one they made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotKind {
    /// The one bot each person has in each organization. It can be paused, not deleted or renamed.
    Nexus,
    #[default]
    Custom,
    #[serde(other)]
    Unknown,
}

/// Who owns a bot: a person (on their plan) or the company (its service account and budget).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotOwnerKind {
    #[default]
    Person,
    Company,
    #[serde(other)]
    Unknown,
}

/// How a bot's sessions are paid for. A company bot never uses `Plan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotPays {
    Plan,
    Credits,
    ApiKey,
    #[serde(other)]
    Unknown,
}

/// Where a bot runs: a Nexus cloud machine, or the owner's own runner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotRunsOn {
    #[default]
    Cloud,
    Byoc,
    #[serde(other)]
    Unknown,
}

/// Who sees a bot: the members of its projects, or only its owner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotAudience {
    #[default]
    Projects,
    Private,
    #[serde(other)]
    Unknown,
}

/// What a bot may send without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotTrustLevel {
    Never,
    #[default]
    AskFirst,
    Replies,
    Trusted,
    #[serde(other)]
    Unknown,
}

/// Why a bot is paused. `Owner` and `Admin` pause by hand; only the system lifts the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotPauseReason {
    Owner,
    Admin,
    Quota,
    KillSwitch,
    OwnerLeft,
    SourceRemoved,
    #[serde(other)]
    Unknown,
}

impl BotPauseReason {
    /// A pause the person can lift with resume. The system lifts the others itself.
    pub fn by_hand(self) -> bool {
        matches!(self, BotPauseReason::Owner | BotPauseReason::Admin)
    }
}

/// A tone preset. `Custom` adds none: the job says the tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotTone {
    Calm,
    Warm,
    Direct,
    Lively,
    Custom,
    #[serde(other)]
    Unknown,
}

/// A bot's limits. When one is hit, the bot pauses and tells its owner once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotLimits {
    pub runs_per_hour: u32,
    /// Worker sessions open at once.
    pub max_workers: u32,
    /// Micros of US dollars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_spend_per_run_micros: Option<u64>,
}

/// A bot's standing grants. Without one, a merge or a deploy waits for the owner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct BotGrants {
    pub merge: bool,
    pub deploy: bool,
}

/// How hard a bot's runs reason, as a session's effort. A level this client does not know reads as `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BotEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    #[serde(other)]
    Unknown,
}

impl BotEffort {
    /// The level as Gateway names it; None for one this client does not know.
    pub fn as_str(self) -> Option<&'static str> {
        Some(match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Unknown => return None,
        })
    }
}

/// One bot, as `GET /v1/bots` lists it. Times are RFC 3339 text, as Gateway sends them.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bot {
    pub id: String,
    pub kind: BotKind,
    pub name: String,
    pub job: String,
    pub avatar: Option<String>,
    pub owner_kind: BotOwnerKind,
    /// Set for a personal bot only.
    pub owner_user_id: Option<String>,
    /// The coding agent its sessions run.
    pub agent: String,
    pub model: Option<String>,
    /// The reasoning its runs ask for; the agent's default when None. An older Gateway sends none.
    #[serde(deserialize_with = "lenient")]
    pub effort: Option<BotEffort>,
    /// Whether its runs ask for the model's fast mode. An older Gateway sends none.
    #[serde(deserialize_with = "lenient")]
    pub fast: Option<bool>,
    pub pays: Option<BotPays>,
    pub runs_on: BotRunsOn,
    pub runner_id: Option<String>,
    pub projects: Vec<String>,
    pub skills: Vec<String>,
    pub connectors: Vec<String>,
    pub audience: BotAudience,
    pub trust: BotTrustLevel,
    pub limits: BotLimits,
    pub grants: BotGrants,
    pub tone: Option<BotTone>,
    pub greeting: Option<String>,
    /// A BCP-47 tag.
    pub language: Option<String>,
    pub paused: bool,
    /// Set while paused.
    pub paused_reason: Option<BotPauseReason>,
    pub paused_at: Option<String>,
    /// When a `quota` pause ends.
    pub resumes_at: Option<String>,
    /// Events dropped while it was paused.
    pub skipped_count: u64,
    pub last_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Bot {
    /// The person's own Nexus.
    pub fn is_nexus(&self) -> bool {
        self.kind == BotKind::Nexus
    }
}

/// `GET /v1/bots`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotList {
    #[serde(default, deserialize_with = "objects")]
    pub bots: Vec<Bot>,
}

/// Where a bot run stands. `NeedsDecision` waits for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotRunStatus {
    Queued,
    Running,
    Done,
    Failed,
    NeedsDecision,
    Cancelled,
    Expired,
    #[serde(other)]
    Unknown,
}

/// One run of a bot: one wake-up, by a trigger or by hand.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRun {
    pub id: String,
    pub bot_id: String,
    /// The trigger that woke it; None for a run started by hand.
    #[serde(default)]
    pub trigger_id: Option<String>,
    pub status: BotRunStatus,
    #[serde(default)]
    pub attempt: u32,
    /// Its tools can't write: an untrusted event woke it.
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub spend_micros: u64,
    /// The line the run adds to the bot's memory.
    #[serde(default)]
    pub outcome_line: Option<String>,
    pub queued_at: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
}

/// `GET /v1/bots/{id}/runs`: newest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotRunList {
    #[serde(default, deserialize_with = "objects")]
    pub runs: Vec<BotRun>,
}

/// One line of a bot's memory log.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMemoryLine {
    pub seq: u64,
    pub line: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: String,
}

/// A summary of the lines `from_seq..=to_seq`, at a `level` (1 is the finest).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMemorySummary {
    pub level: u32,
    #[serde(default)]
    pub index: u64,
    pub from_seq: u64,
    pub to_seq: u64,
    pub text: String,
}

/// One item of the memory timeline.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BotMemoryItem {
    Line(BotMemoryLine),
    Summary(BotMemorySummary),
}

/// `GET /v1/bots/{id}/memory`: the items in Gateway's order.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotMemoryView {
    #[serde(default, deserialize_with = "objects")]
    pub items: Vec<BotMemoryItem>,
}

/// `POST /v1/bots`: a new bot. Fields left None take Gateway's defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotRequest {
    pub name: String,
    pub job: String,
    pub owner_kind: BotOwnerKind,
    pub agent: String,
    pub runs_on: BotRunsOn,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The agent's default when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<BotEffort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
    /// `Plan` for a personal bot and `Credits` for a company bot when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pays: Option<BotPays>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connectors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience: Option<BotAudience>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<BotLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grants: Option<BotGrants>,
    /// The policy's cap when None.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust: Option<BotTrustLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<BotTone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// Read `GET /v1/bots`. An answer that is not an object reads as no bots, and a bot without an id is dropped.
pub fn read_list(answer: &Value) -> Vec<Bot> {
    let mut bots = crate::lenient::read::<BotList>(answer).bots;
    bots.retain(|bot| !bot.id.is_empty());
    bots
}

/// Read one bot (`GET`, `POST`, pause and resume answer with it). None when it does not read.
pub fn read_bot(answer: &Value) -> Option<Bot> {
    crate::lenient::object::<Bot>(answer).filter(|bot| !bot.id.is_empty())
}

/// Read `GET /v1/bots/{id}/runs`.
pub fn read_runs(answer: &Value) -> Vec<BotRun> {
    crate::lenient::read::<BotRunList>(answer).runs
}

/// `GET /v1/bots/{id}/runs` read as run cards: the runs with what woke each and the sessions it started.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotRunPage {
    /// Newest first. A card without an id is dropped.
    pub runs: Vec<RunCard>,
    /// The run to ask `before` for the next page; None when no more runs exist.
    pub next_before: Option<String>,
    /// Gateway sent `nextBefore` (even as null): it pages by cursor. An older Gateway leaves it out.
    pub cursor: bool,
}

/// Read `GET /v1/bots/{id}/runs` with its cards and its cursor.
pub fn read_run_page(answer: &Value) -> BotRunPage {
    #[derive(Default, Deserialize)]
    struct Cards {
        #[serde(default, deserialize_with = "objects")]
        runs: Vec<RunCard>,
    }
    let mut runs = crate::lenient::read::<Cards>(answer).runs;
    runs.retain(|card| !card.run.id.is_empty());
    let cursor = answer.get("nextBefore");
    BotRunPage {
        runs,
        next_before: cursor
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty())
            .map(String::from),
        cursor: cursor.is_some(),
    }
}

/// Read `GET /v1/bots/{id}/memory`.
pub fn read_memory(answer: &Value) -> Vec<BotMemoryItem> {
    crate::lenient::read::<BotMemoryView>(answer).items
}

#[cfg(test)]
#[path = "bots_tests.rs"]
mod tests;
