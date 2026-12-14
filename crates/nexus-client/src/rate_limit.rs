//! Gateway's per-caller limit, as a client follows it. Every keyed answer says how many calls are left in the window
//! (`RateLimit-Remaining`) and when the window starts over (`RateLimit-Reset`, whole seconds). A refused call (429
//! `rate_limited`) also says how long to wait (`Retry-After`, whole seconds).
//!
//! A client that runs out holds every call it makes on that credential until the window starts over ([`Hold`]): its
//! other reads would only be refused too, and each refusal still counts. Then it sends the refused call again. Gateway
//! refuses a call over the limit before it does anything, so sending it again is safe for any method.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest a client holds its calls for one answer: Gateway's window is a minute.
pub(crate) const MAX_HOLD: Duration = Duration::from_secs(60);

/// The hold after a 429 that names no wait.
const DEFAULT_HOLD: Duration = Duration::from_secs(1);

/// How many times a refused call is sent again, each after its hold.
pub(crate) const LIMITED_RETRIES: usize = 2;

/// A header's value, whatever the case of its name.
fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// Whole seconds, as Gateway sends `Retry-After` and `RateLimit-Reset`. An HTTP date is not read.
fn seconds(value: Option<&str>) -> Option<Duration> {
    value?.parse::<u64>().ok().map(Duration::from_secs)
}

/// How long an answer asks its client to hold every call: a 429's `Retry-After`, else its `RateLimit-Reset`, else a
/// second; or `RateLimit-Reset` when no call is left in the window (`RateLimit-Remaining: 0`). None while calls are
/// left. At most [`MAX_HOLD`].
pub(crate) fn hold_for(status: u16, headers: &[(String, String)]) -> Option<Duration> {
    let reset = seconds(header(headers, "ratelimit-reset"));
    let hold = if status == 429 {
        seconds(header(headers, "retry-after"))
            .or(reset)
            .unwrap_or(DEFAULT_HOLD)
    } else if header(headers, "ratelimit-remaining") == Some("0") {
        reset?
    } else {
        return None;
    };
    Some(hold.min(MAX_HOLD))
}

/// When a client may send its next call. Gateway limits each credential, so every client of this process with the same
/// Gateway and credential shares one ([`Hold::of`]): every window, view and loop of one app waits for one window.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hold(Arc<Mutex<Option<Instant>>>);

impl Hold {
    /// The hold of `api_key` on Gateway `base` in this process. A client without a credential gets its own.
    pub(crate) fn of(base: &str, api_key: Option<&str>) -> Hold {
        static HOLDS: std::sync::OnceLock<Mutex<HashMap<(String, String), Hold>>> = std::sync::OnceLock::new();
        let Some(api_key) = api_key else {
            return Hold::default();
        };
        let mut holds = HOLDS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        holds
            .entry((base.to_string(), api_key.to_string()))
            .or_default()
            .clone()
    }

    /// Hold every call for `wait` from now, unless a longer hold already stands.
    pub(crate) fn extend(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut held = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if held.is_none_or(|held| held < until) {
            *held = Some(until);
        }
    }

    /// Learn from an answer's status and headers ([`hold_for`]).
    pub(crate) fn learn(&self, status: u16, headers: &[(String, String)]) {
        if let Some(wait) = hold_for(status, headers) {
            self.extend(wait);
        }
    }

    /// How long the next call still waits.
    pub(crate) fn left(&self) -> Option<Duration> {
        let held = *self.0.lock().unwrap_or_else(|p| p.into_inner());
        held.and_then(|until| until.checked_duration_since(Instant::now()))
            .filter(|left| !left.is_zero())
    }

    /// Wait out the hold, if one stands.
    pub(crate) async fn wait(&self) {
        if let Some(left) = self.left() {
            tokio::time::sleep(left).await;
        }
    }
}

#[cfg(test)]
#[path = "rate_limit_tests.rs"]
mod tests;
