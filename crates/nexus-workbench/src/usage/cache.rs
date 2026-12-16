use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::cached_limit::CachedLimit;
use super::model_scope::Scope;
use super::report::public_tier;
use super::{PlanLogin, REPORT_COOLDOWN};
use crate::event::SessionAgent;
use crate::plans::{NoReading, PlanSource, PlanUsage, Resets};
use nexus_client::local_agents::model_match_name;

const MAX_BYTES: u64 = 256 * 1024;
const CACHE_FILE: &str = "round-v1.json";

/// The unfiltered results of one attempt. The lock protects the reservation and result together.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Round {
    started_at: Stamp,
    checked_at: Option<Stamp>,
    pub timed_out: bool,
    pub plans: Vec<Reading>,
}

impl Round {
    pub fn reserved() -> Self {
        Self {
            started_at: Stamp::now(),
            checked_at: None,
            timed_out: false,
            plans: vec![],
        }
    }

    pub fn completed(&mut self, timed_out: bool) {
        self.checked_at = Some(Stamp::now());
        self.timed_out = timed_out;
    }

    pub fn finished(&self) -> bool {
        self.checked_at.is_some()
    }

    pub fn checked_at(&self) -> Option<DateTime<Utc>> {
        self.checked_at.and_then(Stamp::time)
    }

    fn fresh(&self, now: DateTime<Utc>) -> bool {
        let anchor = self.checked_at.unwrap_or(self.started_at);
        anchor.0 >= self.started_at.0
            && anchor
                .time()
                .is_some_and(|at| (now - at).to_std().is_ok_and(|age| age < REPORT_COOLDOWN))
    }
}

/// Milliseconds since the Unix epoch.
#[derive(Clone, Copy, Deserialize, Serialize)]
struct Stamp(i64);

impl Stamp {
    fn now() -> Self {
        Self(Utc::now().timestamp_millis())
    }

    fn time(self) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp_millis(self.0)
    }
}

pub(super) fn read(dir: &Path) -> Option<Round> {
    let path = dir.join(CACHE_FILE);
    let mut bytes = Vec::new();
    open_regular(&path, OpenOptions::new().read(true))
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let round: Round = serde_json::from_slice(&bytes).ok()?;
    round.fresh(Utc::now()).then_some(round)
}

pub(super) fn write(dir: &Path, round: &Round) -> io::Result<()> {
    let bytes = serde_json::to_vec(round)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    crate::private_fs::write(&dir.join(CACHE_FILE), &bytes)
}

pub(super) async fn lock(dir: &Path, deadline: Instant) -> io::Result<File> {
    crate::private_fs::create_dir_all(dir)?;
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    crate::private_fs::restrict_dir(dir)?;

    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = open_regular(&dir.join("round.lock"), &mut options)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                tokio::time::sleep_until((Instant::now() + Duration::from_millis(50)).min(deadline)).await;
            }
            Err(TryLockError::WouldBlock) => return Err(io::ErrorKind::TimedOut.into()),
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

pub(super) fn open_regular(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidData.into()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    #[cfg(unix)]
    {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(file)
}

/// Only fields needed to build a report. Never copy an identity, raw tier name or diagnostic.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reading {
    agent: SessionAgent,
    account: Option<String>,
    profile_key: [u8; 32],
    plan: Option<String>,
    signed_in: bool,
    limits: Vec<CachedLimit>,
    resets: Option<Resets>,
    no_reading: Option<NoReading>,
    google_cloud: bool,
    unavailable: bool,
    source: PlanSource,
    fetched_at: Option<i64>,
}

impl Reading {
    pub fn new(plan: PlanUsage, login: &PlanLogin, profile_key: [u8; 32]) -> Self {
        let public_plan = public_tier(&plan).map(str::to_owned);
        let mut names: Vec<_> = plan
            .limits
            .iter()
            .flat_map(|limit| &limit.models)
            .map(|name| model_match_name(name))
            .collect();
        names.sort_unstable();
        names.dedup();
        Self {
            agent: login.0,
            account: login.1.clone(),
            profile_key,
            plan: public_plan,
            signed_in: plan.signed_in,
            limits: plan
                .limits
                .into_iter()
                .filter_map(|limit| CachedLimit::capture(login.0, limit, &names))
                .collect(),
            resets: plan.resets,
            no_reading: plan
                .no_reading
                .or_else(|| plan.error.is_some().then_some(NoReading::Failed)),
            google_cloud: plan.google_cloud,
            unavailable: plan.unavailable,
            source: plan.source,
            fetched_at: plan.fetched_at,
        }
    }

    pub fn login(&self) -> PlanLogin {
        (self.agent, self.account.clone())
    }

    pub fn for_profile(self, profile_key: Option<&[u8; 32]>) -> (PlanUsage, Vec<Scope>) {
        if profile_key == Some(&self.profile_key) {
            self.into_plan()
        } else {
            (PlanUsage::signed_out(self.agent, self.account), vec![])
        }
    }

    fn into_plan(self) -> (PlanUsage, Vec<Scope>) {
        let (limits, scopes) = self
            .limits
            .into_iter()
            .enumerate()
            .map(|(index, limit)| limit.into_limit(index))
            .unzip();
        let plan = PlanUsage {
            agent: self.agent,
            account: self.account,
            plan: self.plan,
            signed_in: self.signed_in,
            limits,
            resets: self.resets,
            no_reading: self.no_reading,
            google_cloud: self.google_cloud,
            unavailable: self.unavailable,
            source: self.source,
            fetched_at: self.fetched_at,
            ..PlanUsage::signed_out(self.agent, None)
        };
        (plan, scopes)
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
