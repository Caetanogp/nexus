//! Reads that every caller in one app shares. Nexus Desktop reads the organization's settings from many places: each
//! window's Agents tab and side chat, every session start, the sync engine and the team views. Each read used to be its
//! own call, so one person spent their rate limit on the same answer many times a minute.
//!
//! A path listed in [`SHARED`] is read once for every client of the same credential on the same Gateway in this process.
//! The answer stands for the path's time. Callers that ask while a read is out wait for it, instead of sending their
//! own. A successful write to the path through any of those clients drops the answer, so the next read is fresh.
//! A failed read is not kept: the next caller reads again.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::client::Exchange;

/// The shared reads, and how long each answer stands. The organization's settings change rarely; an admin's change
/// reaches every app within this time. The sync engine keeps its own copy at most as long again
/// (`SETTINGS_MAX_AGE` in `nexus-workbench`), so the content policy is still followed within a minute.
pub(crate) const SHARED: &[(&str, Duration)] = &[(crate::team::ORG_SETTINGS, Duration::from_secs(30))];

/// The time `path`'s answer stands, when it is a shared read. A query makes it another read.
fn stands(path: &str) -> Option<Duration> {
    SHARED.iter().find(|(shared, _)| *shared == path).map(|(_, time)| *time)
}

/// One shared path of one credential: the answer kept, and the one read out at a time.
#[derive(Debug, Default)]
struct Slot {
    /// Held while a read is out: a second caller waits for it.
    reading: tokio::sync::Mutex<()>,
    /// The last answer, when it was read, and the writes counted before the read began.
    kept: Mutex<Option<(Instant, u64, Exchange)>>,
    /// Successful writes to the path. An answer read across one is not kept.
    writes: AtomicU64,
}

impl Slot {
    fn fresh(&self, time: Duration) -> Option<Exchange> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.as_ref()
            .filter(|(at, writes, _)| at.elapsed() < time && *writes == self.writes.load(Ordering::SeqCst))
            .map(|(_, _, answer)| answer.clone())
    }
}

/// The shared reads of one credential on one Gateway in this process ([`SharedReads::of`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedReads(Arc<Mutex<HashMap<String, Arc<Slot>>>>);

/// Whose reads are shared: the Gateway, the credential, and the headers each call sends.
type Sharer = (String, String, String);

impl SharedReads {
    /// The shared reads of `api_key` on Gateway `base`, for clients that send the same `headers` with each call: a header
    /// can change what Gateway answers. A client without a credential shares nothing with others.
    pub(crate) fn of(base: &str, api_key: Option<&str>, headers: &[(String, String)]) -> SharedReads {
        static ALL: std::sync::OnceLock<Mutex<HashMap<Sharer, SharedReads>>> = std::sync::OnceLock::new();
        let Some(api_key) = api_key else {
            return SharedReads::default();
        };
        let mut sent: Vec<String> = headers
            .iter()
            .map(|(name, value)| format!("{}: {value}", name.to_ascii_lowercase()))
            .collect();
        sent.sort();
        let mut all = ALL
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        all.entry((base.to_string(), api_key.to_string(), sent.join("\n")))
            .or_default()
            .clone()
    }

    fn slot(&self, path: &str) -> Arc<Slot> {
        let mut slots = self.0.lock().unwrap_or_else(|p| p.into_inner());
        slots.entry(path.to_string()).or_default().clone()
    }

    /// `GET path`: the kept answer while it stands, else the answer of the read that is out, else `read()`'s. None when
    /// `path` is not a shared read: the caller sends its own.
    pub(crate) async fn read<F, E>(&self, path: &str, read: impl FnOnce() -> F) -> Option<Result<Exchange, E>>
    where
        F: Future<Output = Result<Exchange, E>>,
    {
        let time = stands(path)?;
        let slot = self.slot(path);
        if let Some(answer) = slot.fresh(time) {
            return Some(Ok(answer));
        }
        let _reading = slot.reading.lock().await;
        // The read this caller waited for may have answered.
        if let Some(answer) = slot.fresh(time) {
            return Some(Ok(answer));
        }
        let writes = slot.writes.load(Ordering::SeqCst);
        let answer = read().await;
        if let Ok(exchange) = &answer
            && (200..300).contains(&exchange.status)
        {
            *slot.kept.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), writes, exchange.clone()));
        }
        Some(answer)
    }

    /// A write to `path` answered `status`: a success drops the shared answer, so the next read is fresh.
    pub(crate) fn wrote(&self, path: &str, status: u16) {
        if stands(path).is_none() || !(200..300).contains(&status) {
            return;
        }
        let slot = self.slot(path);
        slot.writes.fetch_add(1, Ordering::SeqCst);
        *slot.kept.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(test)]
#[path = "shared_read_tests.rs"]
mod tests;
