//! Whether Nexus servers hold the organization's Remote control sessions (`GET /v1/orgs/session-encryption`), read
//! through the app's Gateway client at launch, on each new sign-in and then every 15 minutes. Each app window shows the
//! notice at its foot (`workspace/notice_host/held.rs`).
//!
//! - An owner or admin of a company organization chooses: Keep end-to-end encryption (`PUT` `endToEnd: true`) or
//!   Start now (`PUT` `endToEnd: false`).
//! - Any other member of a company organization reads the same text, with no choice.
//! - A personal account reads that Nexus servers store its sessions, with a link to the privacy policy.
//! - Nothing when an admin kept end-to-end encryption, or when the Gateway sends no `notice` (an older Gateway).
//!
//! While `notice.waiting` is true the session server refuses the organization (409 `end_to_end_org`), and the app stays
//! on the sealed path. That is not an error, and this notice does not mention it.
//!
//! Dismiss hides the notice on this computer only. The keys go to a small file in the app's data folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use nexus_client::Client;
use nexus_client::session_encryption::PATH;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

/// How often the reader reads again.
const POLL: Duration = Duration::from_secs(15 * 60);
/// How often the reader checks whether the person signed in or out.
const KEY_CHECK: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const FILE: &str = "held-session-notice.json";
/// The most dismissed keys kept: one per organization and date is plenty.
const MAX_KEYS: usize = 64;

/// The privacy policy that the personal notice links to.
pub const PRIVACY_POLICY_URL: &str = "https://github.com/nexus-xyz/nexus/blob/main/PRIVACY.md";

/// What the Gateway tells the person. `held_from` is Unix ms, or None when the date is not set yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldNotice {
    pub personal: bool,
    pub held_from: Option<i64>,
    pub waiting: bool,
    pub admin_chose: bool,
}

/// The organization's session encryption. `notice` is None on an older Gateway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encryption {
    pub end_to_end: Option<bool>,
    pub notice: Option<HoldNotice>,
}

/// Which notice a person sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An owner or admin of a company organization: Keep end-to-end encryption and Start now.
    Decide,
    /// Another member of a company organization: the text alone.
    Inform,
    /// A personal account: the text and the privacy policy.
    Personal,
}

/// The notice to draw. `key` names what Dismiss hides: a new date makes a new key, so the notice shows again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub kind: Kind,
    pub held_from: Option<i64>,
    pub key: String,
}

/// What the reader knows: the last answer, the keys dismissed here, and how the last choice went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feed {
    pub encryption: Option<Encryption>,
    pub dismissed: BTreeSet<String>,
    /// A choice is on its way to the Gateway.
    pub choosing: bool,
    /// The last choice failed: the notice says so and stays.
    pub failed: bool,
}

/// The Gateway's answer, or None when the body is not one. A `notice` that is not complete counts as absent.
pub fn parse(body: &Value) -> Option<Encryption> {
    let object = body.as_object()?;
    let end_to_end = object.get("endToEnd").and_then(Value::as_bool);
    let notice = object.get("notice").and_then(Value::as_object).and_then(|notice| {
        Some(HoldNotice {
            personal: notice.get("personal")?.as_bool()?,
            held_from: notice.get("heldFrom").and_then(Value::as_i64),
            waiting: notice.get("waiting").and_then(Value::as_bool).unwrap_or(false),
            admin_chose: notice.get("adminChose").and_then(Value::as_bool).unwrap_or(false),
        })
    });
    Some(Encryption { end_to_end, notice })
}

/// An owner or an admin: the people who answer the notice.
pub fn answers(role: &str) -> bool {
    matches!(role, "owner" | "admin")
}

/// The notice for a person, or None. Nothing without a notice, or when an admin kept end-to-end encryption. An owner or
/// admin who already chose sees nothing either.
pub fn shown(encryption: Option<&Encryption>, admin: bool) -> Option<Shown> {
    let encryption = encryption?;
    let notice = encryption.notice?;
    if notice.admin_chose && encryption.end_to_end == Some(true) {
        return None;
    }
    if notice.personal {
        return Some(Shown {
            kind: Kind::Personal,
            held_from: notice.held_from,
            key: "personal".into(),
        });
    }
    if admin && notice.admin_chose {
        return None;
    }
    Some(Shown {
        kind: if admin { Kind::Decide } else { Kind::Inform },
        held_from: notice.held_from,
        key: format!(
            "company:{}",
            notice.held_from.map_or("soon".into(), |at| at.to_string())
        ),
    })
}

/// The key Dismiss keeps for organization `org`.
pub fn dismiss_key(org: &str, shown: &Shown) -> String {
    format!("{org}:{}", shown.key)
}

/// `held_from` as a date in `zone`, such as "18 December 2026".
pub fn date<Tz: chrono::TimeZone>(held_from: i64, zone: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    let at = chrono::DateTime::from_timestamp_millis(held_from)?;
    Some(at.with_timezone(zone).format("%-d %B %Y").to_string())
}

/// After a choice the Gateway took: the notice of an admin who chose, until the next read says more.
fn chose(encryption: Option<Encryption>, end_to_end: bool) -> Option<Encryption> {
    encryption.map(|mut encryption| {
        encryption.end_to_end = Some(end_to_end);
        if let Some(notice) = encryption.notice.as_mut() {
            notice.admin_chose = true;
        }
        encryption
    })
}

/// The keys dismissed on this computer.
fn load(path: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value.get("dismissed")?.as_array().map(|keys| {
                keys.iter()
                    .filter_map(Value::as_str)
                    .take(MAX_KEYS)
                    .map(String::from)
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Save the keys. A failure is logged and costs only the next launch's memory of them.
fn save(path: &Path, keys: &BTreeSet<String>) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, json!({ "dismissed": keys }).to_string())?;
        std::fs::rename(&temporary, path)
    };
    if let Err(error) = write() {
        log::warn!("the dismissed held-session notice was not saved: {error}");
    }
}

fn file() -> Option<PathBuf> {
    crate::paths::own_data_dir().map(|dir| dir.join(FILE))
}

/// What a window asks of the reader.
enum Ask {
    Choose(bool),
    Dismiss(String),
}

static CURRENT: OnceLock<watch::Sender<Feed>> = OnceLock::new();
static ASKS: OnceLock<mpsc::UnboundedSender<Ask>> = OnceLock::new();

fn current() -> &'static watch::Sender<Feed> {
    CURRENT.get_or_init(|| watch::Sender::new(Feed::default()))
}

/// Each change of what the reader knows, from what it knows now.
pub fn subscribe() -> watch::Receiver<Feed> {
    current().subscribe()
}

/// An owner's or admin's answer: `true` keeps end-to-end encryption, `false` lets Nexus servers hold the sessions now.
pub fn choose(end_to_end: bool) {
    if let Some(asks) = ASKS.get() {
        let _ = asks.send(Ask::Choose(end_to_end));
    }
}

/// Hide the notice with `key` (`dismiss_key`) on this computer, for good.
pub fn dismiss(key: String) {
    if let Some(asks) = ASKS.get() {
        let _ = asks.send(Ask::Dismiss(key));
    }
}

/// Read now, on each new sign-in and every 15 minutes, on a thread of its own, for the life of the process.
/// `current_client` gives the app's signed-in Gateway client (`gateway::current_client` in `main.rs`).
pub fn start(current_client: fn() -> Option<Client>) {
    let (send, receive) = mpsc::unbounded_channel();
    if ASKS.set(send).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("nexus-held-sessions".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                return;
            };
            runtime.block_on(run(receive, current_client));
        });
    if let Err(error) = spawned {
        log::warn!("the held-session reader did not start: {error}");
    }
}

/// The Gateway's answer, or None for a failure, an older Gateway or a body that is not one.
async fn read(client: &Client) -> Option<Encryption> {
    let answer = tokio::time::timeout(CALL_TIMEOUT, client.get(PATH)).await.ok()?.ok()?;
    parse(&answer)
}

async fn put(client: &Client, end_to_end: bool) -> bool {
    let call = client.put(PATH, json!({ "endToEnd": end_to_end }));
    matches!(tokio::time::timeout(CALL_TIMEOUT, call).await, Ok(Ok(_)))
}

async fn run(mut asks: mpsc::UnboundedReceiver<Ask>, current_client: fn() -> Option<Client>) {
    let path = file();
    let mut feed = Feed {
        dismissed: path.as_deref().map(load).unwrap_or_default(),
        ..Feed::default()
    };
    publish(&feed);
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
            // Another person or organization: forget the old answer and read now.
            key = Some(signed);
            feed.encryption = None;
            feed.failed = false;
            due = tokio::time::Instant::now();
            publish(&feed);
        }
        if tokio::time::Instant::now() >= due {
            // Signed out: no organization, so no notice.
            feed.encryption = if client.signed_in() { read(&client).await } else { None };
            due = tokio::time::Instant::now() + POLL;
            publish(&feed);
        }
        tokio::select! {
            ask = asks.recv() => match ask {
                None => return,
                Some(Ask::Dismiss(dismissed)) => {
                    if feed.dismissed.len() < MAX_KEYS && feed.dismissed.insert(dismissed) {
                        if let Some(path) = &path {
                            save(path, &feed.dismissed);
                        }
                        publish(&feed);
                    }
                }
                Some(Ask::Choose(end_to_end)) => {
                    feed.choosing = true;
                    feed.failed = false;
                    publish(&feed);
                    let saved = put(&client, end_to_end).await;
                    feed.choosing = false;
                    feed.failed = !saved;
                    if saved {
                        feed.encryption = chose(feed.encryption, end_to_end);
                        // The Gateway's own word follows soon after.
                        due = tokio::time::Instant::now() + KEY_CHECK;
                    }
                    publish(&feed);
                }
            },
            _ = tokio::time::sleep(KEY_CHECK.min(due.saturating_duration_since(tokio::time::Instant::now()))) => {}
        }
    }
}

fn publish(feed: &Feed) {
    current().send_if_modified(|shown| {
        let changed = shown != feed;
        if changed {
            *shown = feed.clone();
        }
        changed
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD_FROM: i64 = 1_800_000_000_000;

    fn company(end_to_end: Option<bool>, admin_chose: bool) -> Encryption {
        Encryption {
            end_to_end,
            notice: Some(HoldNotice {
                personal: false,
                held_from: Some(HELD_FROM),
                waiting: true,
                admin_chose,
            }),
        }
    }

    #[test]
    fn an_owner_or_admin_of_a_company_chooses() {
        let shown = shown(Some(&company(None, false)), true).unwrap();
        assert_eq!(shown.kind, Kind::Decide);
        assert_eq!(shown.held_from, Some(HELD_FROM));
        assert_eq!(shown.key, format!("company:{HELD_FROM}"));
        assert_eq!(dismiss_key("org_1", &shown), format!("org_1:company:{HELD_FROM}"));
    }

    #[test]
    fn a_member_of_a_company_reads_it_with_no_choice() {
        assert_eq!(shown(Some(&company(None, false)), false).unwrap().kind, Kind::Inform);
        // After an admin chose to start now, members still read it.
        assert_eq!(
            shown(Some(&company(Some(false), true)), false).unwrap().kind,
            Kind::Inform
        );
        assert!(
            shown(Some(&company(Some(false), true)), true).is_none(),
            "the admin who chose"
        );
    }

    #[test]
    fn a_personal_account_reads_it_with_the_privacy_policy() {
        let personal = Encryption {
            end_to_end: None,
            notice: Some(HoldNotice {
                personal: true,
                held_from: None,
                waiting: false,
                admin_chose: false,
            }),
        };
        for admin in [true, false] {
            assert_eq!(shown(Some(&personal), admin).unwrap().kind, Kind::Personal);
        }
    }

    #[test]
    fn nothing_when_an_admin_kept_end_to_end_or_the_gateway_sends_no_notice() {
        for admin in [true, false] {
            assert!(shown(Some(&company(Some(true), true)), admin).is_none());
            let older = Encryption {
                end_to_end: Some(false),
                notice: None,
            };
            assert!(shown(Some(&older), admin).is_none());
            assert!(shown(None, admin).is_none());
        }
    }

    #[test]
    fn parses_the_answer_and_an_absent_or_broken_notice_is_none() {
        let body = json!({ "endToEnd": null, "updatedAt": null, "notice": { "personal": false, "heldFrom": HELD_FROM, "waiting": true, "adminChose": false } });
        assert_eq!(parse(&body), Some(company(None, false)));
        assert_eq!(
            parse(&json!({ "endToEnd": true })),
            Some(Encryption {
                end_to_end: Some(true),
                notice: None
            })
        );
        assert_eq!(parse(&json!({ "notice": { "heldFrom": 1 } })).unwrap().notice, None);
        let soon = parse(&json!({ "notice": { "personal": false, "heldFrom": null } })).unwrap();
        assert_eq!(shown(Some(&soon), true).unwrap().key, "company:soon");
        assert_eq!(parse(&json!([])), None);
    }

    #[test]
    fn a_choice_hides_the_admins_notice_until_the_next_read() {
        for end_to_end in [true, false] {
            let after = chose(Some(company(None, false)), end_to_end);
            assert!(shown(after.as_ref(), true).is_none());
        }
        assert_eq!(chose(None, true), None);
    }

    #[test]
    fn only_owners_and_admins_answer() {
        assert!(answers("owner") && answers("admin"));
        assert!(!answers("member") && !answers(""));
    }

    #[test]
    fn the_date_is_the_day_in_the_zone() {
        assert_eq!(date(HELD_FROM, &chrono::Utc).as_deref(), Some("15 January 2027"));
        let behind = chrono::FixedOffset::west_opt(12 * 3600).unwrap();
        assert_eq!(date(HELD_FROM, &behind).as_deref(), Some("14 January 2027"));
    }

    #[test]
    fn dismissed_keys_survive_a_restart_and_a_broken_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE);
        assert!(load(&path).is_empty());
        let keys: BTreeSet<String> = ["org_1:personal".to_string()].into();
        save(&path, &keys);
        assert_eq!(load(&path), keys);
        std::fs::write(&path, "{").unwrap();
        assert!(load(&path).is_empty());
    }
}
