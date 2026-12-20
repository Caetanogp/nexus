//! Read Grok billing without creating a conversation or sending a prompt.
//! Only sessions in this desktop process suppress its standalone probe.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::time::Instant;

use super::{from_acp, profile, read_verified_log};
use crate::driver::{Out, Protocol};
use crate::event::SessionAgent;
use crate::harness::PlanProbe;
use crate::plans::{NoReading, PlanUsage, TierUpdate};
use crate::process::{self, Spawn};

pub(crate) const METHOD: &str = "_x.ai/billing";
const DEADLINE: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(300);
const FRESH: Duration = Duration::from_secs(60);
const PREFLIGHT: Duration = Duration::from_secs(4);
const LOG_BUDGET: Duration = Duration::from_secs(1);

/// The installed build at this path. Replacing or updating the file invalidates method discovery.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Binary {
    path: PathBuf,
    file: Option<(SystemTime, u64)>,
}

impl Binary {
    fn new(path: PathBuf) -> Self {
        let file = std::fs::metadata(&path)
            .ok()
            .and_then(|metadata| Some((metadata.modified().ok()?, metadata.len())));
        Self { path, file }
    }
}

#[derive(Default)]
struct Cache {
    open: usize,
    next: Option<Instant>,
    last: HashMap<(Option<PathBuf>, Binary), PlanUsage>,
    last_live_at: Option<Instant>,
    last_poll_at: Option<Instant>,
    versions: HashMap<Binary, Option<String>>,
    unsupported: HashSet<(Binary, Option<String>)>,
}

impl Cache {
    fn unsupported(&self, binary: &Binary, version: Option<&str>) -> bool {
        self.unsupported.contains(&(binary.clone(), version.map(str::to_owned)))
    }

    fn known_unsupported(&self, binary: &Binary) -> bool {
        // On Windows a launcher can stay in place while the agent behind it changes.
        // Initialize to discover its actual version before suppressing billing.
        !cfg!(windows)
            && self
                .versions
                .get(binary)
                .is_some_and(|version| self.unsupported(binary, version.as_deref()))
    }

    fn mark_unsupported(&mut self, binary: &Binary, version: Option<String>) {
        self.versions.insert(binary.clone(), version.clone());
        self.unsupported.insert((binary.clone(), version));
        self.last.retain(|(_, installed), _| installed != binary);
    }

    fn poll_at(&self, now: Instant) -> Instant {
        const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
        let fresh = self.last_live_at.map(|last| last + FRESH);
        let outstanding = self.last_poll_at.map(|last| last + REPLY_TIMEOUT);
        fresh.into_iter().chain(outstanding).max().map_or(now, |at| at.max(now))
    }

    fn reserve(&mut self, now: Instant) -> bool {
        if self.open != 0 || self.next.is_some_and(|next| now < next) {
            return false;
        }
        self.next = Some(now + INTERVAL);
        true
    }
}

fn cache() -> MutexGuard<'static, Cache> {
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
    CACHE.lock().unwrap_or_else(|error| error.into_inner())
}

/// Keep the background probe from starting a second Grok process while this session is open.
pub(crate) struct Session {
    profile: Option<PathBuf>,
    binary: Binary,
}

impl Session {
    pub(crate) fn open(spawn: &Spawn) -> Self {
        cache().open += 1;
        Self {
            profile: profile(&spawn.env),
            binary: Binary::new(spawn.program.clone()),
        }
    }

    pub(crate) fn poll_at(&self, protocol: &dyn Protocol) -> Option<Instant> {
        let due = protocol.plan_poll_at()?;
        let cache = cache();
        if cache.unsupported(&self.binary, protocol.plan_version()) {
            return None;
        }
        Some(due.max(cache.poll_at(Instant::now())))
    }

    pub(crate) fn poll_plan(&self, protocol: &mut dyn Protocol) -> Vec<Out> {
        let mut cache = cache();
        let now = Instant::now();
        if cache.unsupported(&self.binary, protocol.plan_version()) || cache.poll_at(now) > now {
            return Vec::new();
        }
        let out = protocol.poll_plan();
        if !out.is_empty() {
            cache.last_poll_at = Some(now);
        }
        out
    }

    pub(crate) fn answered(&self, workbench: &crate::Workbench, reply: BillingReply) {
        match reply {
            BillingReply::Usage(plan) => {
                crate::plan_tier::after_read(self.profile.as_deref(), &plan);
                let mut cache = cache();
                if plan.signed_in {
                    cache.last_live_at = Some(Instant::now());
                }
                cache
                    .last
                    .insert((self.profile.clone(), self.binary.clone()), plan.clone());
                drop(cache);
                emit(workbench, plan);
            }
            BillingReply::Missing(version) => {
                cache().mark_unsupported(&self.binary, version);
                if let Some(path) = self.profile.clone() {
                    let workbench = workbench.clone();
                    nexus_task::spawn(async move {
                        if let Some(mut plan) = fallback(path, Instant::now() + LOG_BUDGET).await {
                            explain_empty_reading(&mut plan, NoReading::Unsupported);
                            emit(&workbench, plan);
                        }
                    });
                }
            }
        }
    }
}

fn emit(workbench: &crate::Workbench, plan: PlanUsage) {
    workbench.report_plan(crate::plan_book::PlanReport {
        agent: SessionAgent::Grok,
        account: None,
        limits: plan.limits.clone(),
        at: crate::now_ms(),
        snapshot: Some(Box::new(plan)),
    });
}

impl Drop for Session {
    fn drop(&mut self) {
        cache().open -= 1;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BillingReply {
    Usage(PlanUsage),
    Missing(Option<String>),
}

pub(crate) fn auth_required(message: &Value) -> bool {
    matches!(
        message.pointer("/error/code").and_then(Value::as_i64),
        Some(crate::acp::AUTH_REQUIRED | 401)
    ) || reports_required_auth(&message["result"])
}

fn reports_required_auth(answer: &Value) -> bool {
    answer["authRequired"] == true
        || answer
            .get("authMethods")
            .and_then(Value::as_array)
            .is_some_and(|methods| {
                methods.iter().any(|method| {
                    method["required"].as_bool() == Some(true) || method["isRequired"].as_bool() == Some(true)
                })
            })
}

/// An explicit auth requirement does not distinguish API-key use from a signed-out login.
/// A bare -32000 means the server failed. It also serves as ACP's auth code.
pub(crate) fn signed_out(message: &Value) -> PlanUsage {
    let code = message.pointer("/error/code").and_then(Value::as_i64);
    let auth = code == Some(401)
        || reports_required_auth(&message["result"])
        || reports_required_auth(&message["error"]["data"])
        || message
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|text| text.trim().eq_ignore_ascii_case("authentication required"));
    PlanUsage {
        no_reading: Some(if auth { NoReading::SignedOut } else { NoReading::Failed }),
        fetched_at: Some(crate::now_ms()),
        ..PlanUsage::signed_out(SessionAgent::Grok, None)
    }
}

/// Record the tier when a log-only read refreshes the cached log.
pub(super) async fn fallback(path: PathBuf, end: Instant) -> Option<PlanUsage> {
    cached_log(&path, end, |profile| {
        let plan = read_verified_log(profile);
        crate::plan_tier::after_read(Some(profile), &plan);
        plan
    })
    .await
}

/// Check saved sign-in only when reading the log. Share its refresh window across callers.
async fn cached_log(path: &Path, end: Instant, read: fn(&Path) -> PlanUsage) -> Option<PlanUsage> {
    type Readings = HashMap<PathBuf, (Instant, PlanUsage)>;
    static LOG: LazyLock<tokio::sync::Mutex<Readings>> = LazyLock::new(Default::default);
    tokio::time::timeout_at(end, async {
        let mut log = LOG.lock().await;
        let now = Instant::now();
        if let Some((at, plan)) = log.get(path)
            && now.duration_since(*at) < FRESH
        {
            return Some(plan.clone());
        }
        let previous = log
            .get(path)
            .map(|(_, plan)| plan.clone())
            .unwrap_or_else(|| PlanUsage::signed_out(SessionAgent::Grok, None));
        log.insert(path.to_path_buf(), (now, previous));
        let profile = path.to_path_buf();
        let plan = nexus_task::spawn_blocking(move || read(&profile)).await.ok()?;
        log.insert(path.to_path_buf(), (now, plan.clone()));
        Some(plan)
    })
    .await
    .ok()
    .flatten()
}

fn recent_log(path: &Path) -> bool {
    std::fs::metadata(path.join("logs/unified.jsonl"))
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < FRESH)
}

fn prefer(last: Option<PlanUsage>, log: Option<PlanUsage>) -> PlanUsage {
    match (last, log) {
        (Some(last), Some(log)) if log.signed_in && log.fetched_at > last.fetched_at => log,
        (Some(last), _) => last,
        (None, Some(log)) => log,
        (None, None) => PlanUsage::signed_out(SessionAgent::Grok, None),
    }
}

fn explain_empty_reading(plan: &mut PlanUsage, reason: NoReading) {
    if plan.limits.is_empty() {
        plan.no_reading = Some(reason);
    }
}

pub(crate) async fn read_live(probe: PlanProbe, tier: TierUpdate) -> PlanUsage {
    let end = Instant::now() + DEADLINE;
    let checked_at = crate::now_ms();
    let path = profile(&probe.env);
    let binary = Binary::new(probe.program.clone());
    let key = (path.clone(), binary.clone());
    let recent = path.as_deref().is_some_and(recent_log);
    let (attempt, unsupported, last) = {
        let mut cache = cache();
        let unsupported = cache.known_unsupported(&binary);
        let last = cache.last.get(&key).cloned();
        if !unsupported && cache.open != 0 {
            return prefer(last, None);
        }
        if !unsupported
            && cache.next.is_some_and(|next| Instant::now() < next)
            && let Some(plan) = last
        {
            return plan;
        }
        (
            !recent && !unsupported && cache.reserve(Instant::now()),
            unsupported,
            last,
        )
    };
    let result = if attempt {
        tokio::time::timeout_at(end - LOG_BUDGET, probe_live(probe, &binary))
            .await
            .unwrap_or(Some(ProbeReply::Failed))
    } else {
        None
    };
    let failed = matches!(&result, Some(ProbeReply::Failed));
    let missing = matches!(&result, Some(ProbeReply::Billing(BillingReply::Missing(_))));
    let unsupported = match result {
        Some(ProbeReply::Billing(BillingReply::Usage(plan))) => {
            if tier == TierUpdate::Remember {
                crate::plan_tier::after_read(path.as_deref(), &plan);
            }
            let mut cache = cache();
            if plan.signed_in {
                cache.last_live_at = Some(Instant::now());
            }
            cache.last.insert(key, plan.clone());
            return plan;
        }
        Some(ProbeReply::Billing(BillingReply::Missing(version))) => {
            cache().mark_unsupported(&binary, version);
            true
        }
        Some(ProbeReply::KnownUnsupported) => true,
        None if !attempt && !recent && !unsupported && last.is_some() => return prefer(last, None),
        Some(ProbeReply::Failed) | None => unsupported,
    };
    let log = match (path.as_deref(), tier) {
        (Some(path), TierUpdate::Remember) => cached_log(path, end, read_verified_log).await,
        (Some(path), TierUpdate::Skip) => {
            let path = path.to_path_buf();
            tokio::time::timeout_at(end, nexus_task::spawn_blocking(move || read_verified_log(&path)))
                .await
                .ok()
                .and_then(Result::ok)
        }
        (None, _) => None,
    };
    // Only an actual newer log entry replaces a live reading after a temporary failure.
    let last = (!unsupported)
        .then(|| cache().last.get(&key).cloned().or(last))
        .flatten();
    let mut plan = if recent
        && log
            .as_ref()
            .is_some_and(|plan| plan.signed_in && plan.fetched_at.is_some())
    {
        prefer(None, log)
    } else {
        prefer(last, log)
    };
    if !plan.source.is_live() || unsupported {
        plan.source = crate::plans::PlanSource::Cached { checked_at };
    }
    if missing {
        explain_empty_reading(&mut plan, NoReading::Unsupported);
    } else if failed {
        explain_empty_reading(&mut plan, NoReading::Failed);
    }
    if tier == TierUpdate::Remember {
        crate::plan_tier::after_read(path.as_deref(), &plan);
    }
    plan
}

enum ProbeReply {
    Billing(BillingReply),
    KnownUnsupported,
    Failed,
}

async fn probe_live(probe: PlanProbe, binary: &Binary) -> Option<ProbeReply> {
    let cwd = probe.cwd.unwrap_or_else(std::env::temp_dir);
    let mut env = probe.env;
    nexus_local_agents::grok::subscription_env(&mut env);
    let spawn = Spawn {
        program: probe.program,
        args: crate::harness::grok::stdio_args(),
        env,
        cwd,
    };
    let preflight = Instant::now() + PREFLIGHT;
    let (program, cwd, env) = (spawn.program.clone(), spawn.cwd.clone(), spawn.env.clone());
    let checked = tokio::time::timeout_at(
        preflight,
        nexus_task::spawn_blocking(move || {
            let limit = preflight.saturating_duration_since(Instant::now());
            if limit.is_zero() {
                return None;
            }
            nexus_local_agents::grok::check_subscription_within(&program, &cwd, &env, limit).ok()
        }),
    )
    .await;
    if !matches!(checked, Ok(Ok(Some(())))) {
        return Some(ProbeReply::Failed);
    }
    let child = {
        let cache = cache();
        if cache.open != 0 || cache.known_unsupported(binary) {
            return None;
        }
        match process::spawn(&spawn) {
            Ok(child) => child,
            Err(_) => return Some(ProbeReply::Failed),
        }
    };
    Some(exchange(ProbeChild(child), binary).await.unwrap_or(ProbeReply::Failed))
}
/// The deadline drops the exchange, also killing the whole process group.
struct ProbeChild(tokio::process::Child);

impl Drop for ProbeChild {
    fn drop(&mut self) {
        process::kill(self.0.id());
        let _ = self.0.start_kill();
    }
}

async fn exchange(mut child: ProbeChild, binary: &Binary) -> Option<ProbeReply> {
    let mut stdin = child.0.stdin.take()?;
    let stdout = child.0.stdout.take()?;
    let mut stderr = child.0.stderr.take()?;
    let mut reader = crate::lines::Lines::new(BufReader::new(stdout), crate::lines::MAX_LINE, "Grok billing");
    let rpc = async {
        let mut buffer = Vec::new();
        let init = json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize",
            "params": crate::acp::initialize_params()
        });
        stdin.write_all(format!("{init}\n").as_bytes()).await.ok()?;
        let initialized = response(&mut reader, &mut buffer, 1).await?;
        let version = initialized
            .pointer("/result/agentInfo/version")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if auth_required(&initialized) {
            return Some(ProbeReply::Billing(BillingReply::Usage(signed_out(&initialized))));
        }
        if !crate::harness::grok::AUTH.accepts(&initialized["result"]["authMethods"]) {
            return None;
        }
        if cache().unsupported(binary, version.as_deref()) {
            return Some(ProbeReply::KnownUnsupported);
        }
        let request = json!({"jsonrpc":"2.0","id":2,"method":METHOD,"params":{}});
        stdin.write_all(format!("{request}\n").as_bytes()).await.ok()?;
        let reply = response(&mut reader, &mut buffer, 2).await?;
        let reply = if reply.pointer("/error/code").and_then(Value::as_i64) == Some(-32601) {
            BillingReply::Missing(version)
        } else if auth_required(&reply) {
            BillingReply::Usage(signed_out(&reply))
        } else if reply.get("error").is_none()
            && let Some(plan) = reply.get("result").and_then(|result| from_acp(result, crate::now_ms()))
        {
            BillingReply::Usage(plan)
        } else {
            return Some(ProbeReply::Failed);
        };
        Some(ProbeReply::Billing(reply))
    };
    tokio::pin!(rpc);
    // Drain stderr without collecting vendor output.
    tokio::select! {
        answer = &mut rpc => answer,
        _ = async { let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await; } => rpc.await,
    }
}

async fn response<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut crate::lines::Lines<R>,
    buffer: &mut Vec<u8>,
    id: u64,
) -> Option<Value> {
    loop {
        if reader.next(buffer).await.ok()? == 0 {
            return None;
        }
        let message = serde_json::from_slice::<Value>(buffer).ok();
        buffer.clear();
        if let Some(message) = message
            && message.get("method").is_none()
            && message.get("id").and_then(Value::as_u64) == Some(id)
        {
            return Some(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_share_live_freshness_and_in_flight_requests() {
        let now = Instant::now();
        let cache = Cache {
            last_live_at: Some(now),
            last_poll_at: Some(now),
            ..Cache::default()
        };
        assert_eq!(cache.poll_at(now + FRESH - Duration::from_secs(1)), now + FRESH);
        assert_eq!(cache.poll_at(now + FRESH), now + FRESH);
    }

    #[test]
    fn only_a_newer_verified_log_can_replace_the_last_live_reading() {
        let auth = json!({"error": {"code": -32000, "message": "Authentication required"}});
        let live = PlanUsage {
            signed_in: true,
            fetched_at: Some(50),
            ..signed_out(&auth)
        };
        let log = |at| PlanUsage {
            signed_in: true,
            fetched_at: Some(at),
            source: crate::plans::PlanSource::Cached { checked_at: at },
            ..signed_out(&auth)
        };
        assert_eq!(prefer(Some(live.clone()), Some(log(49))), live);
        assert_eq!(prefer(Some(live), Some(log(51))), log(51));
    }

    #[test]
    fn a_background_probe_reserves_five_minutes_and_waits_for_open_sessions() {
        let mut cache = Cache::default();
        let binary = Binary::new("fake-grok".into());
        let now = Instant::now();
        cache.open = 1;
        assert!(!cache.reserve(now));
        cache.open = 0;
        assert!(cache.reserve(now));
        assert!(!cache.reserve(now + INTERVAL - Duration::from_secs(1)));
        assert!(cache.reserve(now + INTERVAL));
        cache.mark_unsupported(&binary, Some("2.0.5".into()));
        assert!(cache.unsupported(&binary, Some("2.0.5")));
        assert!(!cache.unsupported(&binary, Some("2.0.6")));
    }
}
