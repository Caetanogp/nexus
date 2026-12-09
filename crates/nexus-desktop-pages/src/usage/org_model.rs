//! The organization analytics of Usage's Coding agents, Cloud and Artifacts tabs as plain data.
//!
//! Each route's body is read from `serde_json::Value`, like the page's other tabs, with the shapes of the Gateway's
//! contract: `AgentSessionStats`, `AgentSubscriptionUsage`, `CloudUsage` and `ArtifactUsage`. A figure the Gateway reports as `null` stays `None`, and reads "Not measured", never 0.
//! A route this Gateway does not serve is `Load::Ready(None)` (`served`).

use serde_json::Value;

use super::format::text_of;
use super::model::usd_decimal;
use crate::pages::Load;
use crate::pages::ui;

pub(super) const NOT_MEASURED: &str = "Not measured";

/// A route's answer: `Ready(None)` when this Gateway does not serve the route (404, or 405 `method_not_allowed` while
/// its release is out of date), so the tab says "Not measured". Any other error fails the read.
pub(super) fn served<T>(
    answer: nexus_client::Result<Value>,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> Load<Option<T>> {
    match answer {
        Ok(value) => match parse(&value) {
            Some(parsed) => Load::Ready(Some(parsed)),
            None => Load::Failed("Nexus Gateway answered in a shape this app doesn't read.".into()),
        },
        Err(nexus_client::Error::Core(error))
            if error.status == 404 || (error.status == 405 && error.code.as_deref() == Some("method_not_allowed")) =>
        {
            Load::Ready(None)
        }
        Err(error) => Load::Failed(error.to_string().into()),
    }
}

fn whole(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn real(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

/// A string the schema requires, which may be empty (a key with no person).
fn key(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(String::from)
}

fn list<'a>(value: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    value.get(key).and_then(Value::as_array)
}

/* ------------------------------------------------------------------ coding agents: sessions */

/// `AgentSessionCounts`: one set of outcomes. `lost`: quiet for 24 hours, or cut by the 500-session cap.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct SessionCounts {
    pub(super) started: u64,
    pub(super) succeeded: u64,
    pub(super) failed: u64,
    pub(super) interrupted: u64,
    pub(super) lost: u64,
    /// None when no session ended.
    pub(super) success_rate: Option<f64>,
    /// Approximate (log2 buckets); None when no session ended.
    pub(super) median_ms: Option<u64>,
}

impl SessionCounts {
    fn parse(value: &Value) -> Option<SessionCounts> {
        Some(SessionCounts {
            started: whole(value, "started")?,
            succeeded: whole(value, "succeeded")?,
            failed: whole(value, "failed")?,
            interrupted: whole(value, "interrupted")?,
            lost: whole(value, "lost")?,
            success_rate: real(value, "successRate"),
            median_ms: whole(value, "medianDurationMs"),
        })
    }

    /// Sessions that started and have no outcome yet.
    pub(super) fn running(&self) -> u64 {
        self.started
            .saturating_sub(self.succeeded + self.failed + self.interrupted + self.lost)
    }
}

/// `GET /v1/analytics/agents/sessions`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SessionStats {
    /// `scope: member`: only the signed-in person's sessions.
    pub(super) member: bool,
    pub(super) totals: SessionCounts,
    /// One per key (a day, an agent or a route), most sessions first except by day.
    pub(super) groups: Vec<(String, SessionCounts)>,
    /// Sessions started per day, every day of the range, oldest first.
    pub(super) series: Vec<(String, u64)>,
    /// `series` as the chart's bars, kept so render reads them.
    pub(super) bars: Vec<f64>,
}

impl SessionStats {
    pub(super) fn parse(value: &Value) -> Option<SessionStats> {
        let groups = list(value, "groups")?
            .iter()
            .map(|group| Some((key(group, "key")?, SessionCounts::parse(group)?)))
            .collect::<Option<_>>()?;
        let series = list(value, "series")?
            .iter()
            .map(|day| Some((text_of(day, "day")?, whole(day, "started")?)))
            .collect::<Option<Vec<_>>>()?;
        Some(SessionStats {
            bars: series.iter().map(|(_, n)| *n as f64).collect(),
            member: text_of(value, "scope").as_deref() == Some("member"),
            totals: SessionCounts::parse(value.get("totals")?)?,
            groups,
            series,
        })
    }
}

/// An access route's name: through Nexus Gateway, on the person's own plan, or Ori.
pub(super) fn route_label(key: &str) -> String {
    match key {
        "nexus" => "Through Nexus Gateway".into(),
        "subscription" => "Own plan".into(),
        "ori" => "Ori".into(),
        "" => "Unknown".into(),
        other => other.to_string(),
    }
}

/// An agent's name from the catalog (`claude` → Claude Code). An id the catalog does not know stays as text.
pub(super) fn agent_label(key: &str) -> String {
    if key.is_empty() {
        return "Unknown".into();
    }
    nexus_client::agent_entries::Agent::parse(key)
        .map_or_else(|| key.to_string(), |agent| agent.entry().identity.name.to_string())
}

/* ------------------------------------------------------------------ coding agents: own plan */

/// Own-plan figures: each is None when no call was reported. The cost is a list-price estimate, never a charge.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct OwnPlan {
    pub(super) calls: Option<u64>,
    /// Input tokens with the prompt cache's reads and writes.
    pub(super) input_tokens: Option<u64>,
    pub(super) output_tokens: Option<u64>,
    /// Exact decimal string in US dollars (`"12.245000"`).
    pub(super) estimate: Option<String>,
}

impl OwnPlan {
    fn parse(value: &Value) -> OwnPlan {
        let cache = whole(value, "cacheReadTokens").unwrap_or(0) + whole(value, "cacheCreationTokens").unwrap_or(0);
        OwnPlan {
            calls: whole(value, "calls"),
            input_tokens: whole(value, "inputTokens").map(|input| input + cache),
            output_tokens: whole(value, "outputTokens"),
            estimate: text_of(value, "estimatedCostUsdDecimal"),
        }
    }
}

/// `GET /v1/analytics/agents/subscription?groupBy=agent`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OwnPlanUsage {
    /// `scope: own`: only the signed-in person's usage.
    pub(super) own: bool,
    pub(super) totals: OwnPlan,
    /// (agent, figures), highest estimate first.
    pub(super) groups: Vec<(String, OwnPlan)>,
}

impl OwnPlanUsage {
    pub(super) fn parse(value: &Value) -> Option<OwnPlanUsage> {
        let groups = list(value, "groups")?
            .iter()
            .map(|group| (text_of(group, "key").unwrap_or_default(), OwnPlan::parse(group)))
            .collect();
        Some(OwnPlanUsage {
            own: text_of(value, "scope").as_deref() == Some("own"),
            totals: OwnPlan::parse(value.get("totals")?),
            groups,
        })
    }
}

/* ------------------------------------------------------------------ cloud */

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct CloudFigures {
    /// Nexus Cloud machines started (an own server is not counted).
    pub(super) sessions: u64,
    /// Hours the machines ran, each at its own size, as billed.
    pub(super) machine_hours: f64,
    /// Default-size hours the plan's included cloud hours paid.
    pub(super) plan_hours: f64,
}

impl CloudFigures {
    fn parse(value: &Value) -> Option<CloudFigures> {
        Some(CloudFigures {
            sessions: whole(value, "sessionsStarted")?,
            machine_hours: real(value, "machineHours")?,
            plan_hours: real(value, "planHours")?,
        })
    }
}

/// The plan's included cloud hours this usage month.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Allowance {
    pub(super) included: f64,
    pub(super) used: f64,
    pub(super) left: f64,
    /// `YYYY-MM-DD` of the reset.
    pub(super) resets: String,
}

/// `GET /v1/analytics/cloud`, by day or by person.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CloudUsage {
    pub(super) totals: CloudFigures,
    /// By day: (day, figures) for days with usage. By person: (user id, figures), most hours first.
    pub(super) groups: Vec<(String, CloudFigures)>,
    /// Machine hours per day, every day of the range, oldest first.
    pub(super) series: Vec<(String, f64)>,
    /// `series` as the chart's bars.
    pub(super) bars: Vec<f64>,
    /// None without a plan that gives cloud hours.
    pub(super) allowance: Option<Allowance>,
}

impl CloudUsage {
    pub(super) fn parse(value: &Value) -> Option<CloudUsage> {
        let groups = list(value, "groups")?
            .iter()
            .map(|group| {
                let name = key(group, "userId").or_else(|| key(group, "day"))?;
                Some((name, CloudFigures::parse(group)?))
            })
            .collect::<Option<_>>()?;
        let series = list(value, "series")?
            .iter()
            .map(|day| Some((text_of(day, "day")?, real(day, "machineHours")?)))
            .collect::<Option<Vec<_>>>()?;
        // Null without a plan that gives cloud hours; a present allowance must be whole.
        let allowance = match value.get("allowance")? {
            Value::Null => None,
            a => Some(Allowance {
                included: real(a, "includedHours")?,
                used: real(a, "usedHours")?,
                left: real(a, "leftHours")?,
                resets: text_of(a, "resetAt")?.chars().take(10).collect(),
            }),
        };
        Some(CloudUsage {
            bars: series.iter().map(|(_, h)| *h).collect(),
            totals: CloudFigures::parse(value.get("totals")?)?,
            groups,
            series,
            allowance,
        })
    }
}

/* ------------------------------------------------------------------ artifacts */

/// `GET /v1/analytics/artifacts`: counts only, never a title or content.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ArtifactUsage {
    pub(super) pages: u64,
    pub(super) chats: u64,
    pub(super) sessions: u64,
    /// (audience, shares): org, teams, people, external, public.
    pub(super) by_audience: Vec<(String, u64)>,
    /// (user id, shares), most first.
    pub(super) top_authors: Vec<(String, u64)>,
    /// Shares per day, every day of the range, oldest first.
    pub(super) series: Vec<(String, u64)>,
    /// `series` as the chart's bars.
    pub(super) bars: Vec<f64>,
    pub(super) opens: u64,
    pub(super) readers: u64,
    pub(super) requests: u64,
    pub(super) reports: u64,
}

impl ArtifactUsage {
    pub(super) fn parse(value: &Value) -> Option<ArtifactUsage> {
        let published = value.get("published")?;
        let external = value.get("external")?;
        let pairs = |field: &str, name: &str, count: &str| -> Option<Vec<(String, u64)>> {
            Some(
                list(value, field)?
                    .iter()
                    .map(|row| Some((key(row, name)?, whole(row, count)?)))
                    .collect::<Option<_>>()?,
            )
        };
        let series = pairs("series", "day", "published")?;
        Some(ArtifactUsage {
            bars: series.iter().map(|(_, n)| *n as f64).collect(),
            pages: whole(published, "pages")?,
            chats: whole(published, "chats")?,
            sessions: whole(published, "sessions")?,
            by_audience: pairs("byAudience", "audience", "count")?,
            top_authors: pairs("topAuthors", "userId", "count")?,
            series,
            opens: whole(external, "opens")?,
            readers: whole(external, "readers")?,
            requests: whole(external, "requests")?,
            reports: whole(external, "reports")?,
        })
    }

    pub(super) fn published(&self) -> u64 {
        self.pages + self.chats + self.sessions
    }
}

/// An audience's name.
pub(super) fn audience_label(key: &str) -> String {
    match key {
        "org" => "The organization".into(),
        "teams" => "Teams".into(),
        "people" => "Named people".into(),
        "external" => "People outside".into(),
        "public" => "Public link".into(),
        other => other.to_string(),
    }
}

/* ------------------------------------------------------------------ text */

/// A count, or "Not measured" when the Gateway reported none.
pub(super) fn count_text(value: Option<u64>) -> String {
    value.map(ui::count).unwrap_or_else(|| NOT_MEASURED.into())
}

/// A success rate as a whole percent ("87%"), or "Not measured" when no session ended.
pub(super) fn rate_text(rate: Option<f64>) -> String {
    rate.map(|rate| format!("{}%", (rate * 100.).round() as i64))
        .unwrap_or_else(|| NOT_MEASURED.into())
}

/// An approximate duration ("~12 min", "~45 s"), or "Not measured" when no session ended.
pub(super) fn duration_text(ms: Option<u64>) -> String {
    let Some(ms) = ms else { return NOT_MEASURED.into() };
    let seconds = (ms as f64 / 1000.).round() as u64;
    if seconds < 60 {
        return format!("~{seconds} s");
    }
    let minutes = (seconds as f64 / 60.).round() as u64;
    if minutes < 60 {
        return format!("~{minutes} min");
    }
    format!("~{} h {} min", minutes / 60, minutes % 60)
}

/// A list-price estimate ("~$12.245", as `usd_decimal` writes it), or "Not measured" when nothing priced was reported.
pub(super) fn estimate_text(decimal: Option<&str>) -> String {
    decimal
        .map(|decimal| format!("~{}", usd_decimal(decimal)))
        .unwrap_or_else(|| NOT_MEASURED.into())
}

/// Hours with one decimal ("12.5 h").
pub(super) fn hours_text(hours: f64) -> String {
    format!("{hours:.1} h")
}
