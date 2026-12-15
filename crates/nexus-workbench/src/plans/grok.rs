//! Parse the billing data Grok returns over ACP and writes to its own log.

mod probe;
pub(crate) use probe::{BillingReply, METHOD, Session, auth_required, read_live, signed_out};

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use nexus_client::local_agents::{self, Login};
use serde::Deserialize;

use super::{Limit, PlanUsage};
use crate::event::SessionAgent;

const TAIL_BYTES: u64 = 1024 * 1024;
const BILLING_MESSAGE: &str = "billing: fetched credits config";

#[derive(Deserialize)]
struct Line<'a> {
    msg: &'a str,
    ts: &'a str,
    ctx: Billing,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Billing {
    config: Config,
    #[serde(alias = "subscription_tier")]
    subscription_tier: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    credit_usage_percent: f64,
    current_period: Option<Period>,
}

#[derive(Deserialize)]
struct Period {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    end: serde_json::Value,
}

/// Search the last MiB of Grok's own log after the existing check finds a saved plan login.
/// Keep the timestamp from a billing line even if its limit is unsupported.
pub(crate) async fn read(env: HashMap<String, String>) -> PlanUsage {
    match profile(&env) {
        Some(path) => probe::fallback(path, tokio::time::Instant::now() + std::time::Duration::from_secs(1))
            .await
            .unwrap_or_else(|| PlanUsage::signed_out(SessionAgent::Grok, None)),
        None => PlanUsage::signed_out(SessionAgent::Grok, None),
    }
}

fn profile(env: &HashMap<String, String>) -> Option<std::path::PathBuf> {
    local_agents::grok::profile_dir(&|key| env.get(key).cloned())
}

fn read_verified_log(profile: &Path) -> PlanUsage {
    let plan = if local_agents::agents::grok_login(profile) == Some(Login::Plan) {
        read_log(profile)
    } else {
        PlanUsage::signed_out(SessionAgent::Grok, None)
    };
    remember_tier(Some(profile), &plan);
    plan
}

fn remember_tier(profile: Option<&Path>, plan: &PlanUsage) {
    if plan.signed_in {
        crate::plan_tier::remember(SessionAgent::Grok, profile, plan.plan.as_deref());
    } else {
        crate::plan_tier::forget(SessionAgent::Grok, profile);
    }
}

#[cfg(test)]
fn read_profile(profile: &Path, login: Option<Login>) -> PlanUsage {
    if login != Some(Login::Plan) {
        return PlanUsage::signed_out(SessionAgent::Grok, None);
    }
    read_log(profile)
}

fn read_log(profile: &Path) -> PlanUsage {
    let tail = read_tail(&profile.join("logs/unified.jsonl"));
    usage(tail.as_deref())
}

fn read_tail(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let start = metadata.len().saturating_sub(TAIL_BYTES);
    let mut at_line_start = true;
    if start > 0 {
        file.seek(SeekFrom::Start(start - 1)).ok()?;
        let mut preceding = [0];
        file.read_exact(&mut preceding).ok()?;
        at_line_start = preceding[0] == b'\n';
    }
    let mut tail = Vec::new();
    file.take(metadata.len() - start).read_to_end(&mut tail).ok()?;
    if !at_line_start {
        let start = tail.iter().position(|byte| *byte == b'\n')? + 1;
        tail.drain(..start);
    }
    Some(tail)
}

fn usage(tail: Option<&[u8]>) -> PlanUsage {
    let mut plan = PlanUsage::signed_out(SessionAgent::Grok, None);
    plan.signed_in = true;
    tail.and_then(|tail| tail.rsplit(|byte| *byte == b'\n').find_map(read_line))
        .unwrap_or(plan)
}

fn read_line(bytes: &[u8]) -> Option<PlanUsage> {
    let line: Line<'_> = serde_json::from_slice(bytes).ok()?;
    if line.msg != BILLING_MESSAGE {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(line.ts).ok()?.timestamp_millis();
    Some(from_billing(line.ctx, at, true))
}

pub(crate) fn from_acp(result: &serde_json::Value, at: i64) -> Option<PlanUsage> {
    Billing::deserialize(result)
        .ok()
        .map(|billing| from_billing(billing, at, false))
}

fn from_billing(billing: Billing, at: i64, from_log: bool) -> PlanUsage {
    let config = billing.config;
    let limit = config
        .current_period
        .filter(|period| period.kind == "USAGE_PERIOD_TYPE_WEEKLY")
        .and_then(|period| {
            let end = chrono::DateTime::parse_from_rfc3339(period.end.as_str()?).ok()?;
            Some(Limit {
                models: Vec::new(),
                label: "Weekly".into(),
                used_percent: config.credit_usage_percent.clamp(0., 100.),
                resets_at: Some(end.timestamp_millis()),
            })
        });
    PlanUsage {
        plan: billing.subscription_tier.filter(|tier| !tier.is_empty()),
        signed_in: true,
        limits: limit.into_iter().collect(),
        fetched_at: Some(at),
        source: if from_log {
            crate::plans::PlanSource::Cached { checked_at: at }
        } else {
            crate::plans::PlanSource::Live
        },
        ..PlanUsage::signed_out(SessionAgent::Grok, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("nexus-grok-usage-{}", uuid::Uuid::new_v4())))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const AT: i64 = 1_796_139_801_818;
    const RESET: i64 = 1_796_328_330_101;
    const WEEK: &str = r#""currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2026-12-03T20:05:30.101+00:00"}"#;

    fn billing(config: &str) -> String {
        format!(
            r#"{{"ts":"2026-12-01T15:43:21.818Z","msg":"{BILLING_MESSAGE}","ctx":{{"config":{{{config}}},"subscriptionTier":"Free","account":"ignored"}}}}"#
        )
    }

    fn write_log(profile: &Path, contents: impl AsRef<[u8]>) {
        let logs = profile.join("logs");
        std::fs::create_dir_all(&logs).expect("create the log directory");
        std::fs::write(logs.join("unified.jsonl"), contents).expect("write the billing log fixture");
    }

    #[test]
    fn acp_and_log_use_the_same_billing_parser() {
        for config in [
            WEEK.to_string(),
            format!(r#"{WEEK},"creditUsagePercent":9.0"#),
            String::new(),
            WEEK.replace("WEEKLY", "UNKNOWN"),
            WEEK.replace("2026-12-03T20:05:30.101+00:00", "invalid"),
        ] {
            let log = billing(&config);
            let mut logged = read_line(log.as_bytes()).expect("parse the billing log fixture");
            assert!(!logged.source.is_live());
            logged.source = crate::plans::PlanSource::Live;
            let reply: serde_json::Value = serde_json::from_str(&format!(
                r#"{{"config":{{{config}}},"subscription_tier":"Free","isUnifiedBillingUser":true}}"#
            ))
            .expect("parse the ACP billing fixture");
            assert_eq!(from_acp(&reply, AT), Some(logged));
        }
    }

    #[test]
    fn newest_valid_billing_line_wins() {
        let first = billing(&format!(r#"{WEEK},"creditUsagePercent":2"#));
        let latest = billing(&format!(r#"{WEEK},"creditUsagePercent":6.0"#));
        let malformed = billing(&format!(r#"{WEEK},"creditUsagePercent":"bad""#));
        let bad_date = latest.replace("2026-12-01", "2026-99-01");
        let unrelated = latest.replace(BILLING_MESSAGE, "other message");
        let log = format!("{first}\n{latest}\n{malformed}\n{bad_date}\n{unrelated}\n{{");
        let plan = usage(Some(log.as_bytes()));
        assert!(plan.signed_in);
        assert_eq!(plan.agent, SessionAgent::Grok);
        assert_eq!(plan.email, None);
        assert_eq!(plan.account, None);
        assert_eq!(plan.plan.as_deref(), Some("Free"));
        assert_eq!(plan.fetched_at, Some(AT));
        assert_eq!(
            plan.limits,
            [Limit {
                models: Vec::new(),
                label: "Weekly".into(),
                used_percent: 6.,
                resets_at: Some(RESET),
            }]
        );
    }

    #[test]
    fn omitted_percent_is_zero_and_only_a_known_period_has_a_limit() {
        let zero = billing(WEEK);
        assert_eq!(usage(Some(zero.as_bytes())).limits[0].used_percent, 0.);
        for newest in [billing(""), billing(&WEEK.replace("WEEKLY", "UNKNOWN"))] {
            let log = format!("{zero}\n{newest}");
            let plan = usage(Some(log.as_bytes()));
            assert!(plan.signed_in);
            assert_eq!(plan.fetched_at, Some(AT));
            assert!(plan.limits.is_empty());
        }
    }

    #[test]
    fn the_tail_excludes_old_entries_and_mid_line_fragments() {
        let profile = Fixture::new();
        let entry = billing(WEEK);
        let mut log = format!("{entry}\n").into_bytes();
        log.resize(log.len() + TAIL_BYTES as usize, b'x');
        write_log(profile.path(), &log);
        assert!(read_profile(profile.path(), Some(Login::Plan)).limits.is_empty());

        // A matching JSON object inside an oversized line is not a log record.
        let mut fragment = format!("skip{entry}\n").into_bytes();
        fragment.resize(4 + TAIL_BYTES as usize, b'x');
        write_log(profile.path(), &fragment);
        assert!(read_profile(profile.path(), Some(Login::Plan)).limits.is_empty());

        fragment[3] = b'\n';
        write_log(profile.path(), fragment);
        assert_eq!(read_profile(profile.path(), Some(Login::Plan)).limits.len(), 1);
    }

    #[test]
    fn only_a_saved_plan_login_can_read_usage() {
        let profile = Fixture::new();
        let missing = read_profile(profile.path(), Some(Login::Plan));
        assert!(missing.signed_in);
        assert!(missing.limits.is_empty());
        assert!(missing.fetched_at.is_none());

        write_log(profile.path(), billing(WEEK));
        assert_eq!(
            read_profile(profile.path(), None),
            PlanUsage::signed_out(SessionAgent::Grok, None)
        );
        assert_eq!(read_profile(profile.path(), Some(Login::Plan)).limits.len(), 1);
    }

    #[test]
    fn newest_billing_line_with_a_bad_end_keeps_its_tier_and_time_without_an_older_limit() {
        let old = billing(WEEK);
        let newest = old
            .replace("2026-12-03T20:05:30.101+00:00", "bad timestamp")
            .replace("2026-12-01T15:43:21.818Z", "2026-12-01T15:43:22.818Z")
            .replace("Free", "SuperGrok");
        let log = format!("{old}\n{newest}");
        let plan = usage(Some(log.as_bytes()));
        assert_eq!(plan.plan.as_deref(), Some("SuperGrok"));
        assert_eq!(plan.fetched_at, Some(AT + 1_000));
        assert!(plan.limits.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn skips_a_fifo_without_opening_it() {
        let profile = Fixture::new();
        std::fs::create_dir(profile.path()).expect("create the FIFO fixture directory");
        let fifo = profile.path().join("unified.jsonl");
        assert!(
            crate::process::command("mkfifo")
                .arg(&fifo)
                .status()
                .expect("run mkfifo")
                .success()
        );
        let (send, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(read_tail(&fifo)).ok());
        assert!(
            read.recv_timeout(std::time::Duration::from_secs(2))
                .expect("the reader did not block on the FIFO")
                .is_none()
        );
    }

    #[tokio::test]
    async fn absolute_grok_home_then_home_then_userprofile() {
        let home = Fixture::new();
        let user = Fixture::new();
        let override_dir = Fixture::new();
        for (profile, percent) in [
            (home.path().join(".grok"), 1),
            (user.path().join(".grok"), 2),
            (override_dir.path().to_owned(), 3),
        ] {
            write_log(&profile, billing(&format!(r#"{WEEK},"creditUsagePercent":{percent}"#)));
            std::fs::write(
                profile.join("auth.json"),
                r#"{"fixture":{"auth_mode":"oidc","refresh_token":"offline-fixture"}}"#,
            )
            .expect("write the fake saved sign-in");
        }
        let mut env = HashMap::from([
            (
                "HOME".into(),
                home.path().to_str().expect("UTF-8 home fixture path").into(),
            ),
            (
                "USERPROFILE".into(),
                user.path().to_str().expect("UTF-8 user profile fixture path").into(),
            ),
            (
                "GROK_HOME".into(),
                override_dir.path().to_str().expect("UTF-8 Grok fixture path").into(),
            ),
        ]);
        assert_eq!(read(env.clone()).await.limits[0].used_percent, 3.);
        env.insert("GROK_HOME".into(), "relative".into());
        assert_eq!(read(env.clone()).await.limits[0].used_percent, 1.);
        env.insert("GROK_HOME".into(), String::new());
        env.insert("HOME".into(), String::new());
        assert_eq!(read(env).await.limits[0].used_percent, 2.);
    }
}
