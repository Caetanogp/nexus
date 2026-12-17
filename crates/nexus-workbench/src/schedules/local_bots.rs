//! A local bot's runs, in the desktop app while it is open ([`crate::Config::local_bot_runs`]), behind `NEXUS_BOTS`.
//! A personal bot that runs `local` is one whose runs Gateway leaves for its owner's app: on each schedules tick the
//! app renews the runs it holds, finishes the ones whose session ended, and claims new ones.
//!
//! A claimed run starts the way a Workbench schedule's run does: a new session of the bot's agent and model, in the
//! project, worktree, permission mode, effort and payment its trigger's `filter.workbench` names (a moved schedule's,
//! [`super::to_bots`]), with the prompt Gateway built. The app tells Gateway the turn began just before the session
//! starts, so a run is never started twice. When the session's first turn ends, the run is finished: done when the
//! turn completed, with the agent's `OUTCOME:` line (else its last message) as the outcome.
//!
//! The runs the app holds are saved in the store ([`HeldRun`]), so a restart picks them up again ([`next_step`]): a
//! run whose session ended is finished, one whose agent is gone with the app is finished as failed, and one that never
//! began is started now while its lease holds, else left to lapse back to the queue. While the app is closed nothing
//! claims or renews: queued runs wait, and a lapsed run is Gateway's to retry (its turn never began) or to expire.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::to_bots::agent_id;
use crate::event::{Effort, PermissionMode, SessionAgent, TurnStatus, Via, WbEvent};
use crate::{NewThread, NewWorktree, Workbench};

/// The most runs one tick claims.
const CLAIMS_PER_TICK: usize = 4;
/// The longest outcome line Gateway keeps.
const MAX_OUTCOME: usize = 1000;
/// The longest reply Gateway keeps.
const MAX_REPLY: usize = 8000;
/// The marker the run's prompt asks the agent to end with.
const OUTCOME: &str = "OUTCOME:";

/// `POST`: claim the oldest queued run of the caller's local bots. 204 when none waits.
pub const CLAIM: &str = "/v1/bots/local/claim";

fn run_path(run_id: &str, action: &str) -> String {
    format!("/v1/bots/local/runs/{run_id}/{action}")
}

/// A run this app holds, as the store keeps it: what the claim answered, and how far the run got.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldRun {
    pub run_id: String,
    pub token: String,
    /// When the lease ends unless renewed, epoch milliseconds.
    pub lease_until_ms: i64,
    pub claimed_at: i64,
    /// Gateway heard the turn begin: the run is never retried from here.
    pub began: bool,
    /// The session the run started.
    pub thread_id: Option<String>,
    /// The claim as Gateway answered it: the bot, the trigger and the prompt.
    pub claim: Value,
}

/// What a tick does with a run it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Keep holding it.
    Renew,
    /// Start its session now: it was claimed, and the app stopped before the turn began.
    Start,
    /// End it.
    Finish {
        done: bool,
        outcome: Option<String>,
        reply: Option<String>,
    },
    /// Stop holding it: its lease lapsed before its turn began, so Gateway queues it again.
    Release,
}

/// Why a run whose agent is gone failed.
pub const AGENT_GONE: &str = "the app stopped while the agent ran, so its session ended unfinished";
/// Why a run whose session never started failed.
pub const NEVER_STARTED: &str = "the app stopped as the run's session was starting";

/// The step for `run` at `now`: `turn` is its session's first turn's end ([`first_turn`]) and `live` whether its agent
/// still runs in this app.
pub fn next_step(run: &HeldRun, turn: Option<(bool, Option<String>)>, live: bool, now: i64) -> Step {
    match (&run.thread_id, turn) {
        (Some(_), Some((done, last))) => Step::Finish {
            done,
            outcome: last.as_deref().and_then(outcome_of),
            reply: last.map(|last| clip(&last, MAX_REPLY)),
        },
        (Some(_), None) if live => Step::Renew,
        (Some(_), None) => Step::Finish {
            done: false,
            outcome: Some(AGENT_GONE.into()),
            reply: None,
        },
        (None, _) if run.began => Step::Finish {
            done: false,
            outcome: Some(NEVER_STARTED.into()),
            reply: None,
        },
        (None, _) if run.lease_until_ms > now => Step::Start,
        (None, _) => Step::Release,
    }
}

/// The agent Gateway names `id` by, the inverse of [`agent_id`].
pub fn agent_of(id: &str) -> Option<SessionAgent> {
    let agents = [
        SessionAgent::Claude,
        SessionAgent::Codex,
        SessionAgent::Nexus,
        SessionAgent::Antigravity,
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode,
        #[cfg(feature = "grok")]
        SessionAgent::Grok,
    ];
    agents.into_iter().find(|agent| agent_id(*agent) == Some(id))
}

/// The session a claimed run starts, from the claim (`bot`, `trigger`, `prompt`); an error names what is missing.
pub fn new_thread(claim: &Value, orchestration: bool) -> std::result::Result<NewThread, String> {
    let bot = &claim["bot"];
    let workbench = &claim["trigger"]["filter"]["workbench"];
    let project_id = workbench["projectId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("the run's trigger names no Workbench project")?
        .to_string();
    let agent_name = bot["agent"].as_str().unwrap_or_default();
    let agent = agent_of(agent_name).ok_or_else(|| format!("this app does not run the agent {agent_name:?}"))?;
    let permission_mode: PermissionMode =
        serde_json::from_value(workbench["permissionMode"].clone()).unwrap_or(PermissionMode::Default);
    let effort: Option<Effort> = serde_json::from_value(workbench["effort"].clone()).unwrap_or(None);
    let via: Via = serde_json::from_value(workbench["via"].clone()).unwrap_or(match bot["pays"].as_str() {
        Some("plan") => Via::Subscription,
        _ => Via::Nexus,
    });
    Ok(NewThread {
        name: None,
        project_id,
        agent,
        model: bot["model"].as_str().map(str::to_string),
        permission_mode,
        effort,
        via,
        provider: None,
        text: claim["prompt"].as_str().unwrap_or_default().to_string(),
        images: vec![],
        worktree: workbench["worktree"]
            .as_bool()
            .unwrap_or(false)
            .then(NewWorktree::default),
        parent: None,
        orchestration,
        fast: false,
    })
}

/// The first turn's end in `events`: whether it completed, and the agent's last message before it.
pub fn first_turn(events: &[WbEvent]) -> Option<(bool, Option<String>)> {
    let mut last_text = None;
    for event in events {
        match event {
            WbEvent::Text { text, .. } if !text.trim().is_empty() => last_text = Some(text.clone()),
            WbEvent::TurnEnd { status, .. } => return Some((*status == TurnStatus::Completed, last_text)),
            _ => {}
        }
    }
    None
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The outcome line in the agent's last message: its last `OUTCOME:` line, else its last non-empty line.
pub fn outcome_of(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let line = lines
        .iter()
        .rev()
        .find_map(|line| line.strip_prefix(OUTCOME).map(str::trim))
        .or_else(|| lines.last().copied())?;
    (!line.is_empty()).then(|| clip(line, MAX_OUTCOME))
}

impl Workbench {
    /// One tick of the local bots (module docs): the held runs first, then new claims.
    pub(crate) async fn run_local_bots(&self) {
        if !self.config().local_bot_runs || !self.bots_on().await {
            return;
        }
        let Some(gateway) = self.inner.host.bots_gateway() else {
            return;
        };
        self.tend_held_runs(&gateway).await;
        for _ in 0..CLAIMS_PER_TICK {
            match gateway.post(CLAIM, json!({})).await {
                Ok(claim) if claim.is_object() && claim.get("token").is_some() => {
                    let run = HeldRun {
                        run_id: claim["run"]["id"].as_str().unwrap_or_default().to_string(),
                        token: claim["token"].as_str().unwrap_or_default().to_string(),
                        lease_until_ms: claim["leaseUntilMs"].as_i64().unwrap_or_default(),
                        claimed_at: self.config().schedule_clock.now(),
                        began: false,
                        thread_id: None,
                        claim,
                    };
                    self.hold_bot_run(&run);
                    self.start_local_run(&gateway, run).await;
                }
                Ok(_) => break,
                Err(error) => {
                    eprintln!("nexus-workbench: local bots: claim: {error}");
                    break;
                }
            }
        }
    }

    /// Saves `run` as held, so a restart finds it.
    fn hold_bot_run(&self, run: &HeldRun) {
        let scope = self.config().scope;
        if let Err(error) = self.store().save_held_bot_run(&scope, run) {
            eprintln!("nexus-workbench: local bot run {}: {error}", run.run_id);
        }
    }

    fn release_bot_run(&self, run_id: &str) {
        if let Err(error) = self.store().forget_held_bot_run(run_id) {
            eprintln!("nexus-workbench: local bot run {run_id}: {error}");
        }
    }

    /// The step each held run takes ([`next_step`]), done against Gateway.
    async fn tend_held_runs(&self, gateway: &nexus_client::Client) {
        let scope = self.config().scope;
        let runs = match self.store().held_bot_runs(&scope) {
            Ok(runs) => runs,
            Err(error) => {
                eprintln!("nexus-workbench: local bots: {error}");
                return;
            }
        };
        let now = self.config().schedule_clock.now();
        for mut run in runs {
            let (turn, live) = match &run.thread_id {
                Some(thread_id) => {
                    let events: Vec<WbEvent> = self
                        .reader()
                        .events_after(thread_id, 0)
                        .map(|events| events.into_iter().map(|stored| stored.event).collect())
                        .unwrap_or_default();
                    (first_turn(&events), self.live(thread_id).is_some())
                }
                None => (None, false),
            };
            match next_step(&run, turn, live, now) {
                Step::Finish { done, outcome, reply } => {
                    let mut body = json!({ "token": run.token, "done": done });
                    if let Some(outcome) = outcome {
                        body["outcome"] = json!(outcome);
                    }
                    if let Some(reply) = reply {
                        body["reply"] = json!(reply);
                    }
                    if let Err(error) = gateway.post(&run_path(&run.run_id, "finish"), body).await {
                        eprintln!("nexus-workbench: local bot run {}: finish: {error}", run.run_id);
                    }
                    self.release_bot_run(&run.run_id);
                }
                step @ (Step::Renew | Step::Start) => {
                    match gateway
                        .post(&run_path(&run.run_id, "renew"), json!({ "token": run.token }))
                        .await
                    {
                        Ok(lease) => {
                            run.lease_until_ms = lease["leaseUntilMs"].as_i64().unwrap_or(run.lease_until_ms);
                            self.hold_bot_run(&run);
                            if step == Step::Start {
                                self.start_local_run(gateway, run).await;
                            }
                        }
                        // A lost lease (the run ended, or lapsed) is final: stop holding it.
                        Err(error) => {
                            eprintln!("nexus-workbench: local bot run {}: {error}", run.run_id);
                            self.release_bot_run(&run.run_id);
                        }
                    }
                }
                Step::Release => self.release_bot_run(&run.run_id),
            }
        }
    }

    /// Fails a held run with `why`, and stops holding it.
    async fn fail_local_run(&self, gateway: &nexus_client::Client, run: &HeldRun, why: &str) {
        eprintln!("nexus-workbench: local bot run {}: {why}", run.run_id);
        let body = json!({ "token": run.token, "done": false, "outcome": clip(why, MAX_OUTCOME) });
        let _ = gateway.post(&run_path(&run.run_id, "finish"), body).await;
        self.release_bot_run(&run.run_id);
    }

    /// Starts a held run's session (module docs), saving how far it got at each step, so a restart picks it up.
    async fn start_local_run(&self, gateway: &nexus_client::Client, mut run: HeldRun) {
        let new = match new_thread(&run.claim, self.config().subsessions) {
            Ok(new) => new,
            Err(why) => return self.fail_local_run(gateway, &run, &why).await,
        };
        if let Err(why) = self.project(&new.project_id) {
            let why = format!("its project is not on this computer: {why}");
            return self.fail_local_run(gateway, &run, &why).await;
        }
        if let Err(error) = gateway
            .post(&run_path(&run.run_id, "begin"), json!({ "token": run.token }))
            .await
        {
            eprintln!("nexus-workbench: local bot run {}: begin: {error}", run.run_id);
            self.release_bot_run(&run.run_id);
            return;
        }
        run.began = true;
        self.hold_bot_run(&run);
        let attempt = run.claim["run"]["attempt"].as_u64().unwrap_or(1);
        let request_id = format!("botrun:{}:{attempt}", run.run_id);
        let thread = match self.create_thread_once(new, &request_id).await {
            Ok(thread) => thread,
            Err(why) => {
                let why = format!("its session did not start: {why}");
                return self.fail_local_run(gateway, &run, &why).await;
            }
        };
        let name = run.claim["bot"]["name"].as_str().unwrap_or("a bot");
        let text = format!("Nexus started this session for the bot “{name}”, from a run on this computer.");
        if let Err(error) = self.append(&thread.id, WbEvent::Notice { text }) {
            eprintln!("nexus-workbench: {}: {error}", thread.id);
        }
        run.thread_id = Some(thread.id);
        self.hold_bot_run(&run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(workbench: Value) -> Value {
        json!({
            "run": { "id": "brun_1", "attempt": 1 },
            "token": "tok",
            "bot": { "name": "Morning triage", "agent": "claude-code", "model": "opus", "pays": "plan" },
            "trigger": { "filter": { "workbench": workbench } },
            "prompt": "Triage the new issues",
        })
    }

    #[test]
    fn a_claim_starts_the_session_its_schedule_would() {
        let new = new_thread(
            &claim(json!({
                "projectId": "p_1", "worktree": true, "permissionMode": "acceptEdits", "via": "subscription",
            })),
            false,
        )
        .expect("a session");
        assert_eq!(new.project_id, "p_1");
        assert_eq!(new.agent, SessionAgent::Claude);
        assert_eq!(new.model.as_deref(), Some("opus"));
        assert_eq!(new.permission_mode, PermissionMode::AcceptEdits);
        assert_eq!(new.via, Via::Subscription);
        assert!(new.worktree.is_some());
        assert_eq!(new.text, "Triage the new issues");
    }

    #[test]
    fn a_claim_without_a_project_or_with_an_unknown_agent_starts_nothing() {
        assert!(new_thread(&claim(json!({})), false).is_err());
        let mut odd = claim(json!({ "projectId": "p_1" }));
        odd["bot"]["agent"] = json!("someone-else");
        assert!(new_thread(&odd, false).is_err());
        // No payment named: the bot's own.
        let plain = new_thread(&claim(json!({ "projectId": "p_1" })), false).expect("a session");
        assert_eq!(plain.via, Via::Subscription);
        assert!(plain.worktree.is_none());
    }

    #[test]
    fn agents_round_trip_through_gateway_names() {
        for agent in [
            SessionAgent::Claude,
            SessionAgent::Codex,
            SessionAgent::Nexus,
            SessionAgent::Antigravity,
        ] {
            assert_eq!(agent_of(agent_id(agent).expect("built-in agent")), Some(agent));
        }
        assert_eq!(agent_of("nope"), None);
    }

    #[test]
    fn the_first_turn_end_says_done_and_the_last_message() {
        let text = |text: &str| WbEvent::Text {
            id: "t".into(),
            text: text.into(),
            parent: None,
        };
        let end = |status| WbEvent::TurnEnd {
            turn_id: "1".into(),
            status,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        };
        assert_eq!(first_turn(&[text("working")]), None);
        assert_eq!(
            first_turn(&[
                text("a"),
                text("done\nOUTCOME: all green"),
                end(TurnStatus::Completed),
                text("later")
            ]),
            Some((true, Some("done\nOUTCOME: all green".into())))
        );
        assert_eq!(first_turn(&[end(TurnStatus::Error)]), Some((false, None)));
    }

    #[test]
    fn the_outcome_is_the_last_outcome_line_else_the_last_line() {
        assert_eq!(outcome_of("did it\nOUTCOME: e2e green\n").as_deref(), Some("e2e green"));
        assert_eq!(outcome_of("first\nlast line").as_deref(), Some("last line"));
        assert_eq!(outcome_of("  \n "), None);
    }

    fn held(began: bool, thread_id: Option<&str>) -> HeldRun {
        HeldRun {
            run_id: "brun_1".into(),
            token: "tok".into(),
            lease_until_ms: 1_000,
            claimed_at: 0,
            began,
            thread_id: thread_id.map(str::to_string),
            claim: claim(json!({ "projectId": "p_1" })),
        }
    }

    #[test]
    fn a_held_run_picks_up_where_it_stood() {
        // Its session's first turn ended: finished, done as the turn says, with the outcome line.
        let ended = next_step(
            &held(true, Some("t_1")),
            Some((true, Some("did it\nOUTCOME: all green".into()))),
            false,
            500,
        );
        assert_eq!(
            ended,
            Step::Finish {
                done: true,
                outcome: Some("all green".into()),
                reply: Some("did it\nOUTCOME: all green".into()),
            }
        );
        // Its agent still runs: renewed.
        assert_eq!(next_step(&held(true, Some("t_1")), None, true, 500), Step::Renew);
        // Its agent is gone with the app it ran in: failed, saying why.
        assert_eq!(
            next_step(&held(true, Some("t_1")), None, false, 500),
            Step::Finish {
                done: false,
                outcome: Some(AGENT_GONE.into()),
                reply: None,
            }
        );
        // The turn began but no session was saved: failed, never started twice.
        assert_eq!(
            next_step(&held(true, None), None, false, 500),
            Step::Finish {
                done: false,
                outcome: Some(NEVER_STARTED.into()),
                reply: None,
            }
        );
        // Claimed, never begun: started now while the lease holds, else released to the queue.
        assert_eq!(next_step(&held(false, None), None, false, 500), Step::Start);
        assert_eq!(next_step(&held(false, None), None, false, 1_000), Step::Release);
    }

    #[test]
    fn the_store_keeps_held_runs_across_a_restart() {
        let store = crate::store::Store::in_memory().expect("store");
        let mut first = held(false, None);
        first.claimed_at = 2;
        let mut second = held(true, Some("t_2"));
        second.run_id = "brun_2".into();
        second.claimed_at = 1;
        store.save_held_bot_run("org", &first).expect("saves");
        store.save_held_bot_run("org", &second).expect("saves");
        let mut elsewhere = held(false, None);
        elsewhere.run_id = "brun_3".into();
        store.save_held_bot_run("other", &elsewhere).expect("saves");
        // Oldest claim first, this scope only.
        let runs = store.held_bot_runs("org").expect("reads");
        assert_eq!(runs, [second.clone(), first.clone()]);
        // A save replaces the run's row: a restart reads how far it got.
        first.began = true;
        first.thread_id = Some("t_1".into());
        store.save_held_bot_run("org", &first).expect("saves");
        assert_eq!(store.held_bot_runs("org").expect("reads"), [second, first.clone()]);
        store.forget_held_bot_run("brun_2").expect("forgets");
        assert_eq!(store.held_bot_runs("org").expect("reads"), [first]);
    }
}
