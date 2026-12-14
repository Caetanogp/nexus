//! Client notices: short messages from Nexus staff, shown after a command. The Gateway stores them and serves
//! `GET /v1/client-notices`. This module keeps the last answer in `notices.json` next to `update-check.json`, asks the
//! Gateway again only when it is due, and picks what to print. It runs on stderr, never fails, and never waits more
//! than a short timeout. `nexus notices` (`notices.rs`) reads, dismisses and sends them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{create_private_dir, write_private};
use crate::json::{a, pretty, s, t};
use crate::style::{iso, parse_ms};

/// Ask again no sooner than this, whatever the Gateway says.
pub const MIN_POLL_SECONDS: f64 = 5.0 * 60.0;
/// Ask again no later than this.
pub const MAX_POLL_SECONDS: f64 = 24.0 * 60.0 * 60.0;
/// Ask this often when the Gateway names no interval.
pub const DEFAULT_POLL_SECONDS: f64 = 15.0 * 60.0;
/// A critical notice comes back after this long until it is dismissed.
pub const CRITICAL_EVERY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
/// Most notices one run prints.
pub const MOST_PER_RUN: usize = 2;
/// The Gateway must answer inside this time.
pub const ASK_TIMEOUT: Duration = Duration::from_millis(1500);

pub fn notices_cache_path(config_path: &Path) -> PathBuf {
    config_path.parent().unwrap_or(Path::new(".")).join("notices.json")
}

/// Whether the user turned notices off with `NEXUS_NO_NOTICES=1`.
pub fn notices_opted_out(env: &dyn Fn(&str) -> Option<String>) -> bool {
    matches!(env("NEXUS_NO_NOTICES").as_deref(), Some("1") | Some("true"))
}

/// What one request to the Gateway came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// 200: the body and its ETag.
    Fresh { body: Value, etag: Option<String> },
    /// 304: the cached list still holds.
    NotModified,
    /// 404 (an older Gateway), a timeout or any other failure: keep the cached list.
    Failed,
}

/// The saved state: the last answer, and what this computer already showed or dismissed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cache {
    pub core_url: String,
    pub checked_at: Option<String>,
    pub etag: Option<String>,
    pub poll_after_seconds: Option<f64>,
    /// Whether the last answer was read with a key: the org's notices and `dismissed` depend on it.
    pub signed_in: bool,
    pub notices: Vec<Value>,
    /// Notice id to the time it was last printed.
    pub shown: Map<String, Value>,
    /// Notice id to the time it was dismissed on this computer.
    pub dismissed: Map<String, Value>,
}

impl Cache {
    pub fn load(path: &Path) -> Cache {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the cache when it changed. Never fails.
    pub fn save(&self, path: &Path, before: &Cache) {
        if self == before {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = create_private_dir(dir);
        }
        if let Ok(value) = serde_json::to_value(self) {
            let _ = write_private(path, format!("{}\n", pretty(&value)).as_bytes());
        }
    }

    /// The cache for this Gateway: another Gateway starts empty, and a changed sign-in drops the answer but keeps
    /// what this computer showed and dismissed.
    fn for_core(mut self, core_url: &str, signed_in: bool) -> Cache {
        if self.core_url != core_url {
            return Cache {
                core_url: core_url.to_string(),
                signed_in,
                ..Cache::default()
            };
        }
        if self.signed_in != signed_in {
            self.signed_in = signed_in;
            self.checked_at = None;
            self.etag = None;
            self.notices.clear();
        }
        self
    }

    fn poll_ms(&self) -> f64 {
        self.poll_after_seconds
            .unwrap_or(DEFAULT_POLL_SECONDS)
            .clamp(MIN_POLL_SECONDS, MAX_POLL_SECONDS)
            * 1000.0
    }

    fn due(&self, now: f64) -> bool {
        match self.checked_at.as_deref().and_then(parse_ms) {
            None => true,
            Some(at) => now < at || now - at >= self.poll_ms(),
        }
    }

    /// Takes the Gateway's answer into the cache. Counts as a check, whatever the answer was.
    pub fn apply(&mut self, answer: Answer, now: f64) {
        self.checked_at = Some(iso(now));
        let Answer::Fresh { body, etag } = answer else {
            return;
        };
        self.etag = etag;
        self.poll_after_seconds = body.get("pollAfterSeconds").and_then(Value::as_f64);
        let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        if !enabled {
            // Notices are off for now: show nothing, but keep what was shown and dismissed for when they come back.
            self.notices.clear();
            return;
        }
        self.notices = a(&body, "notices").to_vec();
        // Forget what no longer matters, so the file stays small.
        let live: Vec<String> = self
            .notices
            .iter()
            .filter_map(|notice| s(notice, "id").map(String::from))
            .collect();
        self.shown.retain(|id, _| live.contains(id));
        self.dismissed.retain(|id, _| live.contains(id));
    }

    pub fn dismiss(&mut self, id: &str, now: f64) {
        self.dismissed.insert(id.to_string(), Value::String(iso(now)));
    }
}

/// One notice to print: its severity and its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub severity: String,
    pub lines: Vec<String>,
}

/// The notice line: `Notice: <title>. <message> <url>`.
pub fn notice_line(notice: &Value) -> String {
    let title = s(notice, "title").unwrap_or_default().trim();
    let mut line = String::from("Notice: ");
    line.push_str(title);
    if !title.ends_with(['.', '!', '?']) {
        line.push('.');
    }
    for part in [s(notice, "message"), s(notice, "url")] {
        if let Some(part) = part.map(str::trim).filter(|part| !part.is_empty()) {
            line.push(' ');
            line.push_str(part);
        }
    }
    line
}

/// How severe: critical before warning before info.
fn rank(notice: &Value) -> u8 {
    match s(notice, "severity") {
        Some("critical") => 2,
        Some("warning") => 1,
        _ => 0,
    }
}

fn is_critical(notice: &Value) -> bool {
    s(notice, "severity") == Some("critical")
}

/// Whether this notice is due on screen now. Info and warning show once; critical once a day until dismissed.
fn wanted(cache: &Cache, notice: &Value, now: f64) -> bool {
    let Some(id) = s(notice, "id") else {
        return false;
    };
    if t(notice, "dismissed") || cache.dismissed.contains_key(id) {
        return false;
    }
    if s(notice, "endsAt").and_then(parse_ms).is_some_and(|end| end <= now) {
        return false;
    }
    if s(notice, "startsAt")
        .and_then(parse_ms)
        .is_some_and(|start| start > now)
    {
        return false;
    }
    match cache.shown.get(id).and_then(Value::as_str).and_then(parse_ms) {
        None => true,
        Some(at) => is_critical(notice) && (now < at || now - at >= CRITICAL_EVERY_MS),
    }
}

/// The notices to print after a command, if any. Asks the Gateway through `fetch` (the cached ETag, if any) only when
/// a check is due, and saves the cache. Never fails.
pub fn client_notices(
    cache_path: &Path,
    core_url: &str,
    signed_in: bool,
    now: f64,
    fetch: &dyn Fn(Option<&str>) -> Answer,
) -> Vec<Shown> {
    let before = Cache::load(cache_path);
    let mut cache = before.clone().for_core(core_url, signed_in);
    if cache.due(now) {
        let answer = fetch(cache.etag.as_deref());
        cache.apply(answer, now);
    }
    // The Gateway sends the most severe first; sort again so an older answer never hides a critical one.
    let mut due: Vec<&Value> = cache
        .notices
        .iter()
        .filter(|notice| wanted(&cache, notice, now))
        .collect();
    due.sort_by_key(|notice| std::cmp::Reverse(rank(notice)));
    let picked: Vec<Value> = due.into_iter().take(MOST_PER_RUN).cloned().collect();
    let mut shown = Vec::new();
    for notice in picked {
        let id = s(&notice, "id").unwrap_or_default().to_string();
        let mut lines = vec![notice_line(&notice)];
        if is_critical(&notice) {
            lines.push(format!("Dismiss: nexus notices dismiss {id}"));
        }
        cache.shown.insert(id, Value::String(iso(now)));
        shown.push(Shown {
            severity: s(&notice, "severity").unwrap_or("info").to_string(),
            lines,
        });
    }
    cache.save(cache_path, &before);
    shown
}

/// Records a dismissal on this computer, so the after-command display stops at once. Never fails.
pub fn dismiss_locally(cache_path: &Path, core_url: &str, id: &str, now: f64) {
    let before = Cache::load(cache_path);
    let mut cache = before.clone();
    if cache.core_url != core_url {
        cache = Cache {
            core_url: core_url.to_string(),
            ..Cache::default()
        };
    }
    cache.dismiss(id, now);
    cache.save(cache_path, &before);
}

/// Records a list read by `nexus notices` in the cache.
pub fn remember_list(cache_path: &Path, core_url: &str, signed_in: bool, body: &Value, now: f64) {
    let before = Cache::load(cache_path);
    let mut cache = before.clone().for_core(core_url, signed_in);
    cache.apply(
        Answer::Fresh {
            body: body.clone(),
            etag: None,
        },
        now,
    );
    cache.save(cache_path, &before);
}

/// Asks the Gateway for the notices, with a short timeout. Sends `x-nexus-client` and, with a key, the key.
pub fn ask_gateway(core_url: &str, api_key: Option<&str>, etag: Option<&str>) -> Answer {
    let base = core_url.strip_suffix('/').unwrap_or(core_url);
    let mut request = crate::client::http_client()
        .get(format!("{base}/v1/client-notices"))
        .header(crate::client::CLI_VERSION_HEADER, crate::VERSION)
        .header("x-nexus-client", format!("cli/{}", crate::VERSION))
        .timeout(ASK_TIMEOUT);
    if let Some(key) = api_key.filter(|key| !key.is_empty()) {
        request = request.header("authorization", format!("Bearer {key}"));
    }
    if let Some(etag) = etag {
        request = request.header("if-none-match", etag);
    }
    let Ok(response) = request.send() else {
        return Answer::Failed;
    };
    match response.status().as_u16() {
        304 => Answer::NotModified,
        200 => {
            let etag = response
                .headers()
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .map(String::from);
            match response.text().ok().and_then(|text| serde_json::from_str(&text).ok()) {
                Some(body) => Answer::Fresh { body, etag },
                None => Answer::Failed,
            }
        }
        _ => Answer::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CORE: &str = "http://core.test";

    fn notice(id: &str, severity: &str) -> Value {
        json!({
            "id": id, "severity": severity, "title": format!("Title {id}"), "message": "Do this.",
            "url": null, "blocks": false, "startsAt": "2026-12-01T00:00:00Z", "endsAt": "2026-12-20T00:00:00Z",
            "dismissed": false,
        })
    }

    fn fresh(notices: Vec<Value>) -> Answer {
        Answer::Fresh {
            body: json!({ "notices": notices, "enabled": true, "pollAfterSeconds": 900 }),
            etag: Some("\"v1\"".into()),
        }
    }

    fn cache_file() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nexus-client-notices-{}", uuid::Uuid::new_v4()));
        (dir.join("notices.json"), dir)
    }

    fn now() -> f64 {
        parse_ms("2026-12-08T12:00:00Z").expect("time")
    }

    fn texts(shown: &[Shown]) -> Vec<String> {
        shown.iter().flat_map(|one| one.lines.clone()).collect()
    }

    #[test]
    fn asks_only_when_due() {
        let (cache, dir) = cache_file();
        let first = client_notices(&cache, CORE, false, now(), &|etag| {
            assert_eq!(etag, None);
            fresh(vec![notice("ntc_1", "info")])
        });
        assert_eq!(texts(&first), vec!["Notice: Title ntc_1. Do this."]);
        let never = |_: Option<&str>| -> Answer { panic!("not due") };
        assert!(client_notices(&cache, CORE, false, now() + 14.0 * 60_000.0, &never).is_empty());
        // Due after the Gateway's 15 minutes, and the ETag goes along.
        let asked = std::cell::Cell::new(false);
        client_notices(&cache, CORE, false, now() + 15.0 * 60_000.0, &|etag| {
            assert_eq!(etag, Some("\"v1\""));
            asked.set(true);
            Answer::NotModified
        });
        assert!(asked.get());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_poll_interval_is_clamped() {
        let mut cache = Cache::default();
        cache.apply(
            Answer::Fresh {
                body: json!({ "notices": [], "enabled": true, "pollAfterSeconds": 1 }),
                etag: None,
            },
            now(),
        );
        assert_eq!(cache.poll_ms(), MIN_POLL_SECONDS * 1000.0);
        cache.poll_after_seconds = Some(10_000_000.0);
        assert_eq!(cache.poll_ms(), MAX_POLL_SECONDS * 1000.0);
        cache.poll_after_seconds = None;
        assert_eq!(cache.poll_ms(), DEFAULT_POLL_SECONDS * 1000.0);
    }

    #[test]
    fn not_modified_and_failures_keep_the_list_and_count_as_a_check() {
        let (cache, dir) = cache_file();
        client_notices(&cache, CORE, false, now(), &|_| {
            fresh(vec![notice("ntc_1", "critical")])
        });
        let later = now() + CRITICAL_EVERY_MS;
        let shown = client_notices(&cache, CORE, false, later, &|_| Answer::NotModified);
        assert_eq!(shown.len(), 1);
        let shown = client_notices(&cache, CORE, false, later + CRITICAL_EVERY_MS, &|_| Answer::Failed);
        assert_eq!(shown.len(), 1);
        // The failure was a check: the next run does not ask.
        let never = |_: Option<&str>| -> Answer { panic!("not due") };
        assert!(client_notices(&cache, CORE, false, later + CRITICAL_EVERY_MS + 1000.0, &never).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn switched_off_clears_the_list() {
        let (cache, dir) = cache_file();
        client_notices(&cache, CORE, false, now(), &|_| fresh(vec![notice("ntc_1", "info")]));
        let off = Answer::Fresh {
            body: json!({ "notices": [notice("ntc_2", "info")], "enabled": false, "pollAfterSeconds": 900 }),
            etag: None,
        };
        let later = now() + 20.0 * 60_000.0;
        assert!(client_notices(&cache, CORE, false, later, &|_| off.clone()).is_empty());
        assert!(Cache::load(&cache).notices.is_empty());
        // Back on: what was shown before stays shown.
        let back = later + 20.0 * 60_000.0;
        assert!(client_notices(&cache, CORE, false, back, &|_| fresh(vec![notice("ntc_1", "info")])).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn info_and_warning_show_once() {
        let (cache, dir) = cache_file();
        let list = || fresh(vec![notice("ntc_1", "info"), notice("ntc_2", "warning")]);
        assert_eq!(client_notices(&cache, CORE, false, now(), &|_| list()).len(), 2);
        let much_later = now() + 3.0 * CRITICAL_EVERY_MS;
        assert!(client_notices(&cache, CORE, false, much_later, &|_| list()).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn critical_comes_back_daily_with_a_dismiss_line() {
        let (cache, dir) = cache_file();
        let list = || fresh(vec![notice("ntc_1", "critical")]);
        let first = client_notices(&cache, CORE, false, now(), &|_| list());
        assert_eq!(
            texts(&first),
            vec![
                "Notice: Title ntc_1. Do this.".to_string(),
                "Dismiss: nexus notices dismiss ntc_1".to_string()
            ]
        );
        let soon = now() + 3_600_000.0;
        assert!(client_notices(&cache, CORE, false, soon, &|_| list()).is_empty());
        let next_day = now() + CRITICAL_EVERY_MS + 1000.0;
        assert_eq!(client_notices(&cache, CORE, false, next_day, &|_| list()).len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dismissed_notices_stay_hidden() {
        let (cache, dir) = cache_file();
        let from_server = json!({
            "id": "ntc_1", "severity": "critical", "title": "Done.", "message": "m", "dismissed": true,
            "endsAt": "2026-12-20T00:00:00Z",
        });
        assert!(client_notices(&cache, CORE, true, now(), &|_| fresh(vec![from_server.clone()])).is_empty());
        // Dismissed on this computer: hidden at once, even before the next check.
        let (cache2, dir2) = cache_file();
        client_notices(&cache2, CORE, false, now(), &|_| {
            fresh(vec![notice("ntc_2", "critical")])
        });
        dismiss_locally(&cache2, CORE, "ntc_2", now());
        let never = |_: Option<&str>| -> Answer { panic!("not due") };
        assert!(client_notices(&cache2, CORE, false, now() + 60_000.0, &never).is_empty());
        let later = now() + CRITICAL_EVERY_MS * 2.0;
        assert!(
            client_notices(&cache2, CORE, false, later, &|_| fresh(vec![notice(
                "ntc_2", "critical"
            )]))
            .is_empty()
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&dir2).ok();
    }

    #[test]
    fn ended_notices_are_skipped() {
        let (cache, dir) = cache_file();
        let mut ended = notice("ntc_1", "warning");
        ended["endsAt"] = json!("2026-12-08T11:00:00Z");
        assert!(client_notices(&cache, CORE, false, now(), &|_| fresh(vec![ended.clone()])).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_at_most_most_severe_first() {
        let (cache, dir) = cache_file();
        // Out of order on purpose: the CLI sorts again.
        let list = vec![
            notice("ntc_3", "info"),
            notice("ntc_2", "warning"),
            notice("ntc_1", "critical"),
        ];
        let first = client_notices(&cache, CORE, false, now(), &|_| fresh(list.clone()));
        let severities: Vec<&str> = first.iter().map(|one| one.severity.as_str()).collect();
        assert_eq!(severities, vec!["critical", "warning"]);
        // The third one waits for the next run.
        let never = |_: Option<&str>| -> Answer { panic!("not due") };
        let second = client_notices(&cache, CORE, false, now() + 1000.0, &never);
        assert_eq!(texts(&second), vec!["Notice: Title ntc_3. Do this."]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn another_gateway_starts_empty() {
        let (cache, dir) = cache_file();
        client_notices(&cache, CORE, false, now(), &|_| fresh(vec![notice("ntc_1", "info")]));
        let asked = std::cell::Cell::new(false);
        let shown = client_notices(&cache, "http://other.test", false, now() + 1000.0, &|etag| {
            assert_eq!(etag, None);
            asked.set(true);
            Answer::Failed
        });
        assert!(asked.get());
        assert!(shown.is_empty());
        assert_eq!(Cache::load(&cache).core_url, "http://other.test");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_new_sign_in_asks_again_without_the_etag() {
        let (cache, dir) = cache_file();
        client_notices(&cache, CORE, false, now(), &|_| fresh(vec![notice("ntc_1", "info")]));
        let asked = std::cell::Cell::new(false);
        client_notices(&cache, CORE, true, now() + 1000.0, &|etag| {
            assert_eq!(etag, None);
            asked.set(true);
            fresh(vec![notice("ntc_1", "info")])
        });
        assert!(asked.get());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_line_ends_its_title_with_a_full_stop() {
        let mut one = notice("ntc_1", "info");
        one["title"] = json!("Update now!");
        one["url"] = json!("https://nexus.inc/x");
        assert_eq!(notice_line(&one), "Notice: Update now! Do this. https://nexus.inc/x");
        one["title"] = json!("Update now");
        one["message"] = json!("");
        one["url"] = Value::Null;
        assert_eq!(notice_line(&one), "Notice: Update now.");
    }

    #[test]
    fn opt_out_by_environment() {
        assert!(notices_opted_out(
            &|name| (name == "NEXUS_NO_NOTICES").then(|| "1".into())
        ));
        assert!(!notices_opted_out(&|_| None));
    }
}
