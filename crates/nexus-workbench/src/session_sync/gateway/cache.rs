//! The device directory (`GET /v1/devices`) and the organization's settings (`GET /v1/orgs/settings`), kept between
//! reads.
//!
//! The directory's cache serves the device link and its host's bookkeeping (who this computer is, whether a phone
//! may link). Every fresh read refreshes it. It stands [`MAX_AGE`], or [`LINKED_MAX_AGE`] while a phone is linked, and a
//! device it does not know reads it again. The mailbox, key preparation and presence take it only while it is younger
//! than `DIRECTORY_FRESH` (5 s, `gateway.rs`), and verify it each time: a revocation made on another device takes
//! effect within 5 seconds.
//!
//! The settings carry the content policy, so they stand only [`SETTINGS_MAX_AGE`]: an organization that keeps content
//! on the computer is followed within a minute by uploads and by the link's watches. The client shares its own read of
//! them for as long again (`shared_read.rs` in `nexus-client`), so the two add up to a minute.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long the directory's answer stands for the device link.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// How long it stands while a phone is linked: a phone revoked elsewhere is dropped within it.
pub(crate) const LINKED_MAX_AGE: Duration = Duration::from_secs(60);
/// How long the organization's settings stand. Half a minute: the client's shared read may be as old.
pub(crate) const SETTINGS_MAX_AGE: Duration = Duration::from_secs(30);
/// The shortest time between two reads unknown devices from one source (an address, a relay stream) ask for.
pub(crate) const UNKNOWN_EVERY: Duration = Duration::from_secs(30);
/// The shortest time between two such reads from any sources.
pub(crate) const UNKNOWN_ANY: Duration = Duration::from_secs(5);
/// The most sources remembered at once.
const SOURCES: usize = 1024;
/// How long the directory's last answer stands while Gateway cannot be reached: then the link fails closed.
pub(crate) const STALE_MAX: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(crate) struct Cache {
    devices: Mutex<Option<(Instant, Value)>>,
    settings: Mutex<Option<(Instant, Value)>>,
    linked: AtomicBool,
    unknown: Mutex<Unknown>,
}

/// When unknown devices last made the directory be read: by source, and from any.
#[derive(Default)]
struct Unknown {
    any: Option<Instant>,
    sources: HashMap<String, Instant>,
}

fn fresh(slot: &Mutex<Option<(Instant, Value)>>, max_age: Duration) -> Option<Value> {
    slot.lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .filter(|(at, _)| at.elapsed() < max_age)
        .map(|(_, answer)| answer.clone())
}

fn keep(slot: &Mutex<Option<(Instant, Value)>>, answer: &Value) {
    *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), answer.clone()));
}

impl Cache {
    pub(crate) fn devices(&self) -> Option<Value> {
        let max_age = if self.linked.load(Ordering::SeqCst) {
            LINKED_MAX_AGE
        } else {
            MAX_AGE
        };
        fresh(&self.devices, max_age)
    }

    /// The last directory answer when it is younger than `max_age`, however long it was meant to stand.
    pub(crate) fn devices_within(&self, max_age: Duration) -> Option<Value> {
        fresh(&self.devices, max_age)
    }

    pub(crate) fn keep_devices(&self, answer: &Value) {
        keep(&self.devices, answer);
    }

    /// Makes the directory's answer `by` older, as if Gateway had sent it that long before.
    pub(crate) fn age_devices(&self, by: Duration) {
        if let Some((at, _)) = self.devices.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            *at = at.checked_sub(by).unwrap_or(*at);
        }
    }

    pub(crate) fn settings(&self) -> Option<Value> {
        fresh(&self.settings, SETTINGS_MAX_AGE)
    }

    pub(crate) fn keep_settings(&self, answer: &Value) {
        keep(&self.settings, answer);
    }

    pub(crate) fn linked(&self, linked: bool) {
        self.linked.store(linked, Ordering::SeqCst);
    }

    /// Whether an unknown device dialing from `source` may make the directory be read again now: at most once in
    /// [`UNKNOWN_EVERY`] per source and once in [`UNKNOWN_ANY`] overall, so a stranger cannot make this computer read it
    /// on every try, nor spend the reads a newly approved phone needs.
    pub(crate) fn may_refresh(&self, source: &str) -> bool {
        let mut unknown = self.unknown.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if unknown.any.is_some_and(|at| now.duration_since(at) < UNKNOWN_ANY)
            || unknown
                .sources
                .get(source)
                .is_some_and(|at| now.duration_since(*at) < UNKNOWN_EVERY)
        {
            return false;
        }
        unknown.sources.retain(|_, at| now.duration_since(*at) < UNKNOWN_EVERY);
        if unknown.sources.len() >= SOURCES {
            return false;
        }
        unknown.any = Some(now);
        unknown.sources.insert(source.to_string(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_stand_while_fresh() {
        let cache = Cache::default();
        assert!(cache.devices().is_none() && cache.settings().is_none());
        cache.keep_devices(&serde_json::json!({"devices": []}));
        cache.keep_settings(&serde_json::json!({"sessionContent": "user"}));
        assert!(cache.devices().is_some() && cache.settings().is_some());
        assert!(
            SETTINGS_MAX_AGE <= Duration::from_secs(30),
            "with the client's shared read, the content policy is followed within a minute"
        );
        assert!(cache.may_refresh("direct:192.168.1.7"));
        assert!(
            !cache.may_refresh("direct:192.168.1.7"),
            "an unknown device reads the directory at most every 30 s"
        );
        assert!(cache.devices_within(STALE_MAX).is_some());
    }

    #[test]
    fn one_source_cannot_spend_anothers_refreshes() {
        let cache = Cache::default();
        assert!(cache.may_refresh("direct:10.0.0.9"));
        assert!(!cache.may_refresh("direct:10.0.0.9"));
        // Another source waits only the short overall gap, not the first source's 30 s.
        assert!(!cache.may_refresh("relay:dev_new"), "at most one read in 5 s overall");
        cache.unknown.lock().expect("unknown").any = Some(Instant::now() - UNKNOWN_ANY);
        assert!(cache.may_refresh("relay:dev_new"));
        assert!(!cache.may_refresh("direct:10.0.0.9"), "the first source still waits");
    }
}
