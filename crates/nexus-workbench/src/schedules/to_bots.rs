//! Workbench schedules become local bots' triggers, behind `NEXUS_BOTS` and its own opt-in,
//! `NEXUS_BOTS_MOVE_SCHEDULES` ([`enabled_by_env`]), both off by default.
//!
//! Each schedule becomes one personal bot that runs `local` (on this computer, through the app), with one trigger.
//! The schedule stays on this computer, turned off, with a [`Moved`] marker naming its bot, so nothing runs twice. A
//! schedule whose webhook is on stays as it is: its webhook listens on `127.0.0.1`, and a bot's `webhook` trigger is an
//! untrusted event from outside, so it is never moved.
//!
//! What maps:
//!
//! - `Interval` and `Weekly` become a `time` trigger: `everySeconds`, or a `cron` line in this computer's time zone
//!   (`0` is Sunday in both). `Manual` becomes a `manual` trigger.
//! - `catch_up` becomes `catchUp`: `latest`, or `none`.
//! - `max_runs_per_day` becomes the trigger's `maxRunsPerDay`.
//! - The agent and model become the bot's. What a local run needs and a bot does not hold (the project, a new
//!   worktree, the permission mode, the effort and how it is paid) rides in the trigger's `filter`, under `workbench`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Schedule, When};
use crate::Workbench;
use crate::event::SessionAgent;

/// Whether the move is asked for: `NEXUS_BOTS_MOVE_SCHEDULES` is `on`, `1` or `true`.
pub fn enabled_by_env() -> bool {
    std::env::var("NEXUS_BOTS_MOVE_SCHEDULES")
        .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true"))
}

/// The marker a moved schedule keeps: the bot and the trigger it became, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub bot_id: String,
    pub trigger_id: String,
    pub at: i64,
}

/// What one pass moved, and what it left and why.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MoveReport {
    pub moved: Vec<String>,
    /// The schedule's id and why it stays.
    pub kept: Vec<(String, String)>,
}

/// The agent id Gateway names `agent` by.
pub fn agent_id(agent: SessionAgent) -> Option<&'static str> {
    Some(match agent {
        SessionAgent::Acp => return None,
        SessionAgent::Claude => "claude-code",
        SessionAgent::Codex => "codex",
        SessionAgent::Nexus => "nexus",
        SessionAgent::Antigravity => "antigravity",
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode => "opencode",
        #[cfg(feature = "grok")]
        SessionAgent::Grok => "grok",
    })
}

/// The new bot's body: a personal bot that runs `local`, paused when the schedule was off.
pub fn bot_body(schedule: &Schedule) -> Option<Value> {
    let mut body = json!({
        "name": schedule.title,
        "job": schedule.prompt,
        "ownerKind": "person",
        "agent": agent_id(schedule.agent)?,
        "runsOn": "local",
        "pays": if schedule.via == crate::event::Via::Subscription { "plan" } else { "credits" },
    });
    if let Some(model) = &schedule.model {
        body["model"] = json!(model);
    }
    Some(body)
}

/// The trigger's body, in time zone `timezone` (an IANA name).
pub fn trigger_body(schedule: &Schedule, timezone: &str) -> Value {
    let workbench = json!({
        "scheduleId": schedule.id,
        "projectId": schedule.project_id,
        "worktree": schedule.worktree,
        "permissionMode": schedule.permission_mode,
        "effort": schedule.effort,
        "via": schedule.via,
    });
    let mut body = json!({
        "prompt": schedule.prompt,
        "maxRunsPerDay": schedule.max_runs_per_day,
        "filter": { "workbench": workbench },
        "enabled": schedule.enabled,
    });
    let every = |schedule: Value| json!({ "kind": "time", "schedule": schedule });
    let timing = match &schedule.when {
        When::Interval { minutes } => every(json!({ "everySeconds": minutes * 60, "timezone": timezone })),
        When::Weekly { days, minute } => {
            let days = days.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
            let cron = format!("{} {} * * {days}", minute % 60, minute / 60);
            every(json!({ "cron": cron, "timezone": timezone }))
        }
        When::Manual => json!({ "kind": "manual" }),
    };
    for (key, value) in timing.as_object().into_iter().flatten() {
        body[key] = value.clone();
    }
    if body["kind"] == "time" {
        body["catchUp"] = json!(if schedule.catch_up { "latest" } else { "none" });
    }
    body
}

/// This computer's time zone, as an IANA name; UTC when it can't be read.
fn local_timezone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into())
}

fn id_of(answer: &Value) -> Option<String> {
    answer["id"].as_str().filter(|id| !id.is_empty()).map(str::to_string)
}

impl Workbench {
    /// Moves the signed-in organization's schedules to local bots through `gateway` (module docs). A schedule already
    /// moved, or with its webhook on, is left. A bot whose trigger is refused is deleted again, and its schedule
    /// stays as it was.
    pub async fn move_schedules_to_bots(&self, gateway: &nexus_client::Client) -> MoveReport {
        let mut report = MoveReport::default();
        let scope = self.config().scope;
        let schedules = match self.store().schedules(&scope) {
            Ok(schedules) => schedules,
            Err(error) => {
                eprintln!("nexus-workbench: schedules to bots: {error}");
                return report;
            }
        };
        let timezone = local_timezone();
        for schedule in schedules {
            if schedule.moved.is_some() {
                continue;
            }
            if schedule.webhook {
                report
                    .kept
                    .push((schedule.id.clone(), "its webhook listens on this computer only".into()));
                continue;
            }
            let Some(body) = bot_body(&schedule) else {
                report.kept.push((schedule.id, crate::local_acp::LOCAL_ONLY.into()));
                continue;
            };
            let bot = match gateway.post(nexus_client::bots::BOTS, body).await {
                Ok(answer) => id_of(&answer),
                Err(error) => {
                    report
                        .kept
                        .push((schedule.id.clone(), format!("Gateway refused its bot: {error}")));
                    continue;
                }
            };
            let Some(bot) = bot else {
                report
                    .kept
                    .push((schedule.id.clone(), "Gateway answered no bot id".into()));
                continue;
            };
            let triggers = format!("{}/triggers", nexus_client::bots::one(&bot));
            let trigger = match gateway.post(&triggers, trigger_body(&schedule, &timezone)).await {
                Ok(answer) => id_of(&answer),
                Err(error) => {
                    let _ = gateway.delete(&nexus_client::bots::one(&bot)).await;
                    report
                        .kept
                        .push((schedule.id.clone(), format!("Gateway refused its trigger: {error}")));
                    continue;
                }
            };
            let Some(trigger) = trigger else {
                let _ = gateway.delete(&nexus_client::bots::one(&bot)).await;
                report
                    .kept
                    .push((schedule.id.clone(), "Gateway answered no trigger id".into()));
                continue;
            };
            // Read again under the store's lock: a save in between keeps its changes, and only the marker is added.
            let at = self.config().schedule_clock.now();
            let saved = {
                let store = self.store();
                let current = store
                    .schedule(&schedule.id)
                    .ok()
                    .flatten()
                    .filter(|(at, _)| *at == scope);
                current.map(|(_, mut current)| {
                    current.enabled = false;
                    current.next_run_at = None;
                    current.moved = Some(Moved {
                        bot_id: bot.clone(),
                        trigger_id: trigger,
                        at,
                    });
                    store.save_schedule(&scope, &current)
                })
            };
            match saved {
                Some(Ok(())) => report.moved.push(schedule.id),
                Some(Err(error)) => report.kept.push((schedule.id, format!("saving its marker: {error}"))),
                None => {
                    let _ = gateway.delete(&nexus_client::bots::one(&bot)).await;
                    report.kept.push((schedule.id, "it was deleted while it moved".into()));
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{PermissionMode, Via};

    fn schedule(when: When) -> Schedule {
        Schedule {
            id: "s_1".into(),
            project_id: "p_1".into(),
            title: "Morning triage".into(),
            prompt: "Triage the new issues".into(),
            agent: SessionAgent::Claude,
            model: Some("opus".into()),
            permission_mode: PermissionMode::Default,
            effort: None,
            via: Via::Subscription,
            worktree: true,
            when,
            enabled: true,
            max_runs_per_day: 12,
            catch_up: true,
            created_at: 0,
            created_by: None,
            anchor: 0,
            next_run_at: None,
            day: 0,
            runs_on_day: 0,
            runs: Vec::new(),
            webhook: false,
            moved: None,
        }
    }

    #[test]
    fn an_interval_is_every_seconds_and_catch_up_is_latest() {
        let body = trigger_body(&schedule(When::Interval { minutes: 30 }), "America/Sao_Paulo");
        assert_eq!(body["kind"], "time");
        assert_eq!(
            body["schedule"],
            json!({ "everySeconds": 1800, "timezone": "America/Sao_Paulo" })
        );
        assert_eq!(body["catchUp"], "latest");
        assert_eq!(body["maxRunsPerDay"], 12);
        assert_eq!(body["filter"]["workbench"]["projectId"], "p_1");
        assert_eq!(body["filter"]["workbench"]["worktree"], true);
    }

    #[test]
    fn weekly_is_a_cron_line_with_sunday_as_zero() {
        let mut moved = schedule(When::Weekly {
            days: vec![1, 4],
            minute: 9 * 60 + 5,
        });
        moved.catch_up = false;
        let body = trigger_body(&moved, "UTC");
        assert_eq!(body["schedule"]["cron"], "5 9 * * 1,4");
        assert_eq!(body["catchUp"], "none");
    }

    #[test]
    fn manual_is_a_manual_trigger_without_schedule_or_catch_up() {
        let body = trigger_body(&schedule(When::Manual), "UTC");
        assert_eq!(body["kind"], "manual");
        assert!(body.get("schedule").is_none());
        assert!(body.get("catchUp").is_none());
    }

    #[test]
    fn the_bot_is_personal_and_local_and_pays_as_the_schedule_did() {
        let body = bot_body(&schedule(When::Manual)).expect("built-in bot");
        assert_eq!(
            body,
            json!({
                "name": "Morning triage", "job": "Triage the new issues", "ownerKind": "person",
                "agent": "claude-code", "runsOn": "local", "pays": "plan", "model": "opus",
            })
        );
        let mut nexus = schedule(When::Manual);
        nexus.via = Via::Nexus;
        nexus.model = None;
        assert_eq!(bot_body(&nexus).expect("built-in bot")["pays"], "credits");
        assert!(bot_body(&nexus).expect("built-in bot").get("model").is_none());
    }
}
