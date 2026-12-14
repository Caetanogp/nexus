//! The notices Nexus staff send to this build through the Gateway (`GET /v1/client-notices`), read through the app's
//! Gateway client at launch and then every `pollAfterSeconds` of the last answer. Each app window shows one at its foot
//! (`workspace/notice_host.rs`), under any notice of the window's own and over the notice from the downloads bucket
//! (`services/server_notice.rs`), which stays the last resort for a build the Gateway cannot reach.
//!
//! Signed in, the call carries the person's key, so the organization's notices and `dismissed` come back. Signed out,
//! it carries none. A new key reads again at once, because the answer depends on it.
//!
//! - 200: the notices replace what was shown. `enabled: false` clears them.
//! - 304: what was shown stays.
//! - 404: an older Gateway. No notices, and no message about it.
//! - Any other answer, or a network failure: what was shown stays.
//!
//! Dismiss is for good. The ids go to a small file in the app's data folder, and a signed-in person's Dismiss also goes
//! to the Gateway, so the other devices follow. A failed call to the Gateway costs nothing: the file still hides it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use nexus_client::client_notices::{LIST, dismiss as dismiss_path};
use nexus_client::{Client, Method};
use nexus_desktop_updates::notice::allowed;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

/// The poll interval when the Gateway names none.
const DEFAULT_POLL: Duration = Duration::from_secs(15 * 60);
const MIN_POLL: Duration = Duration::from_secs(5 * 60);
const MAX_POLL: Duration = Duration::from_secs(60 * 60);
/// How often the reader checks whether the person signed in or out.
const KEY_CHECK: Duration = Duration::from_secs(10);
/// The largest answer read, in bytes.
const MAX_BYTES: usize = 64 * 1024;
/// The most notices kept from one answer.
const MAX_NOTICES: usize = 20;
const FILE: &str = "client-notices.json";

/// How serious a notice is. The order is the order of severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

/// One notice as the Gateway sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientNotice {
    pub id: String,
    pub severity: Severity,
    pub title: String,
    pub message: String,
    /// Where Open goes. Only a link the notice rule allows.
    pub url: Option<String>,
    /// The Gateway says the person dismissed it, or this computer did.
    pub dismissed: bool,
}

/// What the reader knows after an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    /// The Gateway's order: most severe first, then newest.
    pub notices: Vec<ClientNotice>,
    pub etag: Option<String>,
    pub poll: Duration,
    /// False while Nexus has notices turned off.
    pub enabled: bool,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            notices: Vec::new(),
            etag: None,
            poll: DEFAULT_POLL,
            enabled: true,
        }
    }
}

/// What one call to the Gateway found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// 200, with its body and its `ETag`.
    Answer { body: String, etag: Option<String> },
    /// 304.
    NotModified,
    /// 404: a Gateway without notices.
    Missing,
    /// Any other answer, or no answer.
    Failed,
}

/// The poll interval for `seconds` from the Gateway: 5 to 60 minutes, 15 without one.
pub fn poll_after(seconds: Option<u64>) -> Duration {
    seconds.map_or(DEFAULT_POLL, |seconds| {
        Duration::from_secs(seconds).clamp(MIN_POLL, MAX_POLL)
    })
}

/// An id that is safe to put in a path.
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn text_ok(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

fn severity(name: &str) -> Option<Severity> {
    match name {
        "info" => Some(Severity::Info),
        "warning" => Some(Severity::Warning),
        "critical" => Some(Severity::Critical),
        _ => None,
    }
}

/// The notices in an answer, `enabled` and the poll interval. None when the body is not an answer. A notice that
/// breaks a rule is left out, and the others stay.
pub fn parse(body: &str) -> Option<(Vec<ClientNotice>, bool, Duration)> {
    if body.len() > MAX_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;
    let enabled = object.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let poll = poll_after(object.get("pollAfterSeconds").and_then(Value::as_u64));
    let notices = object
        .get("notices")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(notice).take(MAX_NOTICES).collect())
        .unwrap_or_default();
    Some((notices, enabled, poll))
}

fn notice(value: &Value) -> Option<ClientNotice> {
    let object = value.as_object()?;
    let field = |name: &str| object.get(name).and_then(Value::as_str).map(str::trim);
    let id = field("id").filter(|id| id_ok(id))?;
    let title = field("title").filter(|title| text_ok(title))?;
    let message = field("message").filter(|message| text_ok(message))?;
    Some(ClientNotice {
        id: id.to_string(),
        severity: severity(field("severity")?)?,
        title: title.to_string(),
        message: message.to_string(),
        url: field("url").filter(|url| allowed(url)).map(String::from),
        dismissed: object.get("dismissed").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// What the reader knows after `reply`, from what it knew before.
pub fn next(shown: Feed, reply: Reply) -> Feed {
    match reply {
        Reply::Answer { body, etag } => match parse(&body) {
            Some((notices, enabled, poll)) => Feed {
                notices: if enabled { notices } else { Vec::new() },
                etag,
                poll,
                enabled,
            },
            // An answer that is not one is a failure.
            None => shown,
        },
        Reply::NotModified | Reply::Failed => shown,
        Reply::Missing => Feed::default(),
    }
}

/// `notices` with the ones this computer dismissed marked, to publish.
pub fn marked(notices: &[ClientNotice], local: &BTreeSet<String>) -> Vec<ClientNotice> {
    notices
        .iter()
        .cloned()
        .map(|mut notice| {
            notice.dismissed |= local.contains(&notice.id);
            notice
        })
        .collect()
}

/// Drop the local ids that the Gateway no longer lists. True when any went.
pub fn prune(local: &mut BTreeSet<String>, listed: &[ClientNotice]) -> bool {
    let before = local.len();
    local.retain(|id| listed.iter().any(|notice| &notice.id == id));
    local.len() != before
}

/// The notice a window draws: none while the window has one of its own, else the most severe that is not dismissed.
/// Among equals the Gateway's order stands: the newest first.
pub fn choose(notices: &[ClientNotice], window_busy: bool) -> Option<&ClientNotice> {
    if window_busy {
        return None;
    }
    notices
        .iter()
        .filter(|notice| !notice.dismissed)
        .fold(None, |best: Option<&ClientNotice>, notice| match best {
            Some(best) if best.severity >= notice.severity => Some(best),
            _ => Some(notice),
        })
}

/// The ids dismissed on this computer.
fn load(path: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value.get("dismissed")?.as_array().map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .filter(|id| id_ok(id))
                    .map(String::from)
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Save the ids. A failure is logged and costs only the next launch's memory of them.
fn save(path: &Path, ids: &BTreeSet<String>) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::json!({ "dismissed": ids }).to_string())?;
        std::fs::rename(&temporary, path)
    };
    if let Err(error) = write() {
        log::warn!("the dismissed notices were not saved: {error}");
    }
}

fn file() -> Option<PathBuf> {
    crate::paths::own_data_dir().map(|dir| dir.join(FILE))
}

static CURRENT: OnceLock<watch::Sender<Vec<ClientNotice>>> = OnceLock::new();
static DISMISSALS: OnceLock<mpsc::UnboundedSender<String>> = OnceLock::new();

fn current() -> &'static watch::Sender<Vec<ClientNotice>> {
    CURRENT.get_or_init(|| watch::Sender::new(Vec::new()))
}

/// Each change of the notices, from the ones now. Dismissed ones stay in the list, marked.
pub fn subscribe() -> watch::Receiver<Vec<ClientNotice>> {
    current().subscribe()
}

/// Dismiss `id` for good: on this computer at once, and at the Gateway when the person is signed in.
pub fn dismiss(id: &str) {
    if let Some(dismissals) = DISMISSALS.get() {
        let _ = dismissals.send(id.to_string());
    }
}

async fn read(client: &Client, etag: Option<&str>) -> Reply {
    let extra = etag
        .map(|etag| vec![("if-none-match".to_string(), etag.to_string())])
        .unwrap_or_default();
    let call = client.exchange(Method::GET, LIST, &extra, None);
    let Ok(Ok(exchange)) = tokio::time::timeout(Duration::from_secs(20), call).await else {
        return Reply::Failed;
    };
    match exchange.status {
        200 if exchange.body.len() <= MAX_BYTES => {
            String::from_utf8(exchange.body.to_vec()).map_or(Reply::Failed, |body| {
                let etag = exchange
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
                    .map(|(_, value)| value.clone());
                Reply::Answer { body, etag }
            })
        }
        304 => Reply::NotModified,
        404 => Reply::Missing,
        _ => Reply::Failed,
    }
}

/// Tell the Gateway. Its answer does not matter: the file already hides the notice.
async fn tell(client: &Client, id: &str) {
    if !client.signed_in() {
        return;
    }
    let path = dismiss_path(id);
    let call = client.exchange(Method::POST, &path, &[], None);
    let _ = tokio::time::timeout(Duration::from_secs(20), call).await;
}

/// Read the notices now and then every poll interval, on a thread of its own, for the life of the process.
/// `current_client` gives the app's signed-in Gateway client (`gateway::current_client` in `main.rs`): services read it
/// through this function and do not import the app.
pub fn start(current_client: fn() -> Option<Client>) {
    let (send, receive) = mpsc::unbounded_channel();
    if DISMISSALS.set(send).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("nexus-client-notices".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                return;
            };
            runtime.block_on(run(receive, current_client));
        });
    if let Err(error) = spawned {
        log::warn!("the notice reader did not start: {error}");
    }
}

async fn run(mut dismissals: mpsc::UnboundedReceiver<String>, current_client: fn() -> Option<Client>) {
    let path = file();
    let mut local = path.as_deref().map(load).unwrap_or_default();
    let mut feed = Feed::default();
    let mut key: Option<Option<String>> = None;
    let mut due = tokio::time::Instant::now();
    loop {
        let Some(client) = current_client() else {
            // The Gateway client starts a moment after this reader.
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let signed = client.options().api_key.clone();
        if key.as_ref() != Some(&signed) {
            // The answer depends on the key: forget the old one's version and read now.
            feed.etag = None;
            key = Some(signed);
            due = tokio::time::Instant::now();
        }
        if tokio::time::Instant::now() >= due {
            let reply = read(&client, feed.etag.as_deref()).await;
            let answered = matches!(reply, Reply::Answer { .. });
            feed = next(feed, reply);
            // While notices are off, the list is empty for a while: the dismissed ids stay.
            if answered
                && feed.enabled
                && prune(&mut local, &feed.notices)
                && let Some(path) = &path
            {
                save(path, &local);
            }
            due = tokio::time::Instant::now() + feed.poll;
            publish(&feed, &local);
        }
        tokio::select! {
            id = dismissals.recv() => {
                let Some(id) = id else { return };
                if id_ok(&id) && local.insert(id.clone()) {
                    if let Some(path) = &path {
                        save(path, &local);
                    }
                    publish(&feed, &local);
                }
                tell(&client, &id).await;
            }
            _ = tokio::time::sleep(KEY_CHECK.min(due.saturating_duration_since(tokio::time::Instant::now()))) => {}
        }
    }
}

fn publish(feed: &Feed, local: &BTreeSet<String>) {
    let notices = marked(&feed.notices, local);
    current().send_if_modified(|shown| {
        let changed = *shown != notices;
        *shown = notices;
        changed
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(extra: &str) -> String {
        format!(
            r#"{{"notices":[
                {{"id":"ntc_a","severity":"info","title":"Heads up","message":"A small thing.","url":null,"dismissed":false}},
                {{"id":"ntc_b","severity":"critical","title":"Update now","message":"This fixes a bug.","url":"https://nexus.inc/download","dismissed":false}}
            ],"enabled":true,"pollAfterSeconds":900{extra}}}"#
        )
    }

    fn answer(body: String) -> Reply {
        Reply::Answer {
            body,
            etag: Some("\"v1\"".into()),
        }
    }

    fn notice(id: &str, severity: Severity, dismissed: bool) -> ClientNotice {
        ClientNotice {
            id: id.into(),
            severity,
            title: "Title".into(),
            message: "Message".into(),
            url: None,
            dismissed,
        }
    }

    #[test]
    fn parses_the_answer_and_keeps_only_links_the_rule_allows() {
        let (notices, enabled, poll) = parse(&body("")).unwrap();
        assert!(enabled);
        assert_eq!(poll, Duration::from_secs(900));
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].severity, Severity::Critical);
        assert_eq!(notices[1].url.as_deref(), Some("https://nexus.inc/download"));
        assert_eq!(notices[0].url, None);
        let text = body("").replace("https://nexus.inc/download", "https://evil.example/download");
        assert_eq!(parse(&text).unwrap().0[1].url, None);
        let github = body("").replace(
            "https://nexus.inc/download",
            "https://github.com/nexus-xyz/nexus/releases",
        );
        assert!(parse(&github).unwrap().0[1].url.is_some());
    }

    #[test]
    fn a_notice_that_breaks_a_rule_is_left_out_and_the_rest_stay() {
        let text = r#"{"notices":[
            {"id":"bad id","severity":"info","title":"T","message":"M"},
            {"id":"ntc_1","severity":"loud","title":"T","message":"M"},
            {"id":"ntc_2","severity":"info","title":"","message":"M"},
            {"id":"ntc_3","severity":"warning","title":"T","message":"M","dismissed":true}
        ]}"#;
        let (notices, enabled, poll) = parse(text).unwrap();
        assert!(enabled, "a missing flag means on");
        assert_eq!(poll, DEFAULT_POLL);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].id, "ntc_3");
        assert!(notices[0].dismissed);
        assert!(parse("{").is_none());
        assert!(parse("[]").is_none());
    }

    #[test]
    fn the_poll_interval_is_clamped_to_five_to_sixty_minutes() {
        assert_eq!(poll_after(None), Duration::from_secs(900));
        assert_eq!(poll_after(Some(1)), Duration::from_secs(300));
        assert_eq!(poll_after(Some(300)), Duration::from_secs(300));
        assert_eq!(poll_after(Some(1800)), Duration::from_secs(1800));
        assert_eq!(poll_after(Some(86_400)), Duration::from_secs(3600));
        let (_, _, poll) = parse(&body("").replace("900", "10")).unwrap();
        assert_eq!(poll, Duration::from_secs(300));
    }

    #[test]
    fn an_answer_replaces_the_notices_and_keeps_its_version() {
        let feed = next(Feed::default(), answer(body("")));
        assert_eq!(feed.notices.len(), 2);
        assert_eq!(feed.etag.as_deref(), Some("\"v1\""));
        assert_eq!(feed.poll, Duration::from_secs(900));
    }

    #[test]
    fn not_modified_and_failures_keep_what_was_shown() {
        let feed = next(Feed::default(), answer(body("")));
        assert_eq!(next(feed.clone(), Reply::NotModified), feed);
        assert_eq!(next(feed.clone(), Reply::Failed), feed);
        assert_eq!(next(feed.clone(), answer("{".into())), feed);
    }

    #[test]
    fn an_older_gateway_shows_nothing() {
        let feed = next(Feed::default(), answer(body("")));
        assert_eq!(next(feed, Reply::Missing), Feed::default());
    }

    #[test]
    fn turned_off_clears_the_notices() {
        let feed = next(Feed::default(), answer(body("")));
        let off = body("").replace(r#""enabled":true"#, r#""enabled":false"#);
        let feed = next(feed, answer(off));
        assert!(feed.notices.is_empty());
        assert!(!feed.enabled);
        assert_eq!(feed.etag.as_deref(), Some("\"v1\""));
    }

    #[test]
    fn the_most_severe_notice_that_is_not_dismissed_shows_unless_the_window_has_its_own() {
        let list = vec![
            notice("ntc_a", Severity::Info, false),
            notice("ntc_b", Severity::Critical, false),
            notice("ntc_c", Severity::Critical, false),
            notice("ntc_d", Severity::Warning, false),
        ];
        // The Gateway's order breaks a tie: the first of the equals.
        assert_eq!(choose(&list, false).unwrap().id, "ntc_b");
        assert!(choose(&list, true).is_none());
        let mut list = list;
        list[1].dismissed = true;
        assert_eq!(choose(&list, false).unwrap().id, "ntc_c");
        list[2].dismissed = true;
        assert_eq!(choose(&list, false).unwrap().id, "ntc_d");
        list[3].dismissed = true;
        assert_eq!(choose(&list, false).unwrap().id, "ntc_a");
        list[0].dismissed = true;
        assert!(choose(&list, false).is_none());
    }

    #[test]
    fn a_local_dismissal_marks_the_notice_and_ids_the_gateway_dropped_are_pruned() {
        let listed = vec![
            notice("ntc_a", Severity::Info, false),
            notice("ntc_b", Severity::Info, true),
        ];
        let mut local: BTreeSet<String> = ["ntc_a".to_string(), "ntc_gone".to_string()].into();
        let marked = marked(&listed, &local);
        assert!(marked[0].dismissed && marked[1].dismissed);
        assert!(prune(&mut local, &listed));
        assert_eq!(local, BTreeSet::from(["ntc_a".to_string()]));
        assert!(!prune(&mut local, &listed));
    }

    #[test]
    fn dismissed_ids_survive_a_restart_and_a_broken_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE);
        assert!(load(&path).is_empty());
        let ids: BTreeSet<String> = ["ntc_a".to_string(), "ntc_b".to_string()].into();
        save(&path, &ids);
        assert_eq!(load(&path), ids);
        std::fs::write(&path, "{").unwrap();
        assert!(load(&path).is_empty());
        std::fs::write(&path, r#"{"dismissed":["ntc_a","not safe/../x",3]}"#).unwrap();
        assert_eq!(load(&path), BTreeSet::from(["ntc_a".to_string()]));
    }
}
