//! The HTTP feed against a local fake feed. The fixture is the Nexus app's: a file signed with a disposable test key
//! for version 1.0.0.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::{Channel, fetch_channel, fetch_newest};

const BYTES: &[u8] = include_bytes!("../../fixtures/update.txt");
const KEY: &str = include_str!("../../fixtures/test.pub");
const SIGNATURE: &str = include_str!("../../fixtures/update.txt.sig");
const LATEST: &str = "/desktop/stable/latest.json";
const FILE: &str = "/desktop/stable/1.0.0/update.txt";

type Routes = Vec<(String, u16, Vec<u8>)>;
/// Each request's path and `User-Agent`, in order.
type Agents = Vec<(String, Option<String>)>;

/// A fake feed: each path's status and body, built from the server's own address. Counts the requests per path and
/// keeps the `User-Agent` each one carried (`None` for a request that sent none).
struct Server {
    address: String,
    hits: Arc<Mutex<HashMap<String, usize>>>,
    agents: Arc<Mutex<Agents>>,
}

fn serve(routes: impl FnOnce(&str) -> Routes) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("fake feed");
    let address = format!("http://{}", listener.local_addr().expect("address"));
    let routes: HashMap<_, _> = routes(&address)
        .into_iter()
        .map(|(path, status, body)| (path, (status, body)))
        .collect();
    let hits = Arc::new(Mutex::new(HashMap::new()));
    let counted = hits.clone();
    let agents = Arc::new(Mutex::new(Vec::new()));
    let seen = agents.clone();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else { return };
            connection
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("deadline");
            let mut reader = BufReader::new(&mut connection);
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            let mut agent = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("user-agent")
                {
                    agent = Some(value.trim().to_string());
                }
            }
            let path = first.split(' ').nth(1).unwrap_or("/").to_string();
            seen.lock().unwrap().push((path.clone(), agent));
            *counted.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
            let (status, body) = routes.get(&path).cloned().unwrap_or((404, Vec::new()));
            let _ = write!(
                connection,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nLocation: http://127.0.0.1:1/never\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = connection.write_all(&body);
        }
    });
    Server { address, hits, agents }
}

impl Server {
    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    /// The `User-Agent` of each request to `path`, in order.
    fn agents(&self, path: &str) -> Vec<Option<String>> {
        let agents = self.agents.lock().unwrap();
        agents
            .iter()
            .filter(|(requested, _)| requested == path)
            .map(|(_, agent)| agent.clone())
            .collect()
    }
}

fn manifest(version: &str, url: &str) -> Vec<u8> {
    serde_json::json!({
        "version": version,
        "platforms": { "test": { "url": url, "signature": SIGNATURE.trim() } }
    })
    .to_string()
    .into_bytes()
}

/// A feed announcing 1.0.0 at `FILE`, which serves `bytes`.
fn release(bytes: &[u8]) -> Server {
    let bytes = bytes.to_vec();
    serve(move |address| {
        vec![
            (LATEST.into(), 200, manifest("1.0.0", &format!("{address}{FILE}"))),
            (FILE.into(), 200, bytes),
        ]
    })
}

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "nexus-update-feed-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        )))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn feed(server: &Server, installed: &str, mode: Mode, cache: Option<&Scratch>) -> Feed {
    Feed {
        client: client().expect("client"),
        app: App::Desktop,
        channel: Channel::Stable,
        endpoint: format!("{}{LATEST}", server.address),
        target: "test".into(),
        installed: installed.into(),
        pubkey: KEY.into(),
        mode,
        cef: None,
        cache: cache.map(|scratch| Cache::new(scratch.0.clone())),
        progress: Box::new(|_, _, _, _| {}),
    }
}

async fn check(feed: &Feed) -> Result<Option<Release<Prepared>>, Failure> {
    fetch_channel(feed, &feed.installed, None, Channel::of(&feed.installed)).await
}

#[tokio::test]
async fn a_newer_signed_release_is_downloaded_and_verified() {
    let server = release(BYTES);
    let release = check(&feed(&server, "0.9.0", Mode::Install, None))
        .await
        .expect("checked")
        .expect("a newer release");
    assert_eq!(release.version, "1.0.0");
    assert_eq!(
        release.artifact,
        Prepared::Verified {
            bytes: BYTES.to_vec(),
            url: format!("{}{FILE}", server.address),
            thin: false
        }
    );
}

const THIN: &str = "/desktop/stable/1.0.0/thin.txt";
const CEF: &str = "156.0.15+ab";

/// A feed announcing 1.0.0 with a thin package for `cef` at `thin_url` (under the server's address), which serves
/// `thin`, beside the full package at `FILE`.
fn thin_release(cef: &str, thin_url: &str, thin: Option<&[u8]>) -> Server {
    let (cef, thin_url, thin) = (cef.to_string(), thin_url.to_string(), thin.map(<[u8]>::to_vec));
    serve(move |address| {
        let body = serde_json::json!({
            "version": "1.0.0",
            "platforms": { "test": { "url": format!("{address}{FILE}"), "signature": SIGNATURE.trim() } },
            "thin": { "test": {
                "url": thin_url.replace("{a}", address),
                "signature": SIGNATURE.trim(),
                "size": BYTES.len(),
                "cef": cef,
            } }
        });
        let mut routes = vec![
            (LATEST.into(), 200, body.to_string().into_bytes()),
            (FILE.into(), 200, BYTES.to_vec()),
        ];
        if let Some(thin) = thin {
            routes.push((THIN.into(), 200, thin));
        }
        routes
    })
}

fn thin_feed(server: &Server, cef: Option<&str>) -> Feed {
    Feed {
        cef: cef.map(str::to_string),
        ..feed(server, "0.9.0", Mode::Install, None)
    }
}

#[tokio::test]
async fn a_thin_package_for_the_installed_cef_is_downloaded_instead_of_the_full_one() {
    let server = thin_release(CEF, &format!("{{a}}{THIN}"), Some(BYTES));
    let release = check(&thin_feed(&server, Some(CEF)))
        .await
        .expect("checked")
        .expect("newer");
    assert_eq!(
        release.artifact,
        Prepared::Verified {
            bytes: BYTES.to_vec(),
            url: format!("{}{THIN}", server.address),
            thin: true
        }
    );
    assert_eq!((server.hits(THIN), server.hits(FILE)), (1, 0));
}

#[tokio::test]
async fn thin_updates_off_or_another_cef_take_the_full_package() {
    for (installed, feed_cef) in [(None, CEF), (Some("156.0.15+cd"), CEF), (Some("157.0.1+ab"), CEF)] {
        let server = thin_release(feed_cef, &format!("{{a}}{THIN}"), Some(BYTES));
        let release = check(&thin_feed(&server, installed))
            .await
            .expect("checked")
            .expect("newer");
        assert!(
            matches!(release.artifact, Prepared::Verified { thin: false, .. }),
            "{installed:?}"
        );
        assert_eq!((server.hits(THIN), server.hits(FILE)), (0, 1), "{installed:?}");
    }
}

/// Whatever goes wrong with the thin package (missing, tampered, outside the feed's folder), the full package is
/// downloaded and verified instead, in the same check.
#[tokio::test]
async fn a_thin_package_that_fails_falls_back_to_the_full_one() {
    let cases: [(&str, Option<&[u8]>); 3] = [
        (THIN, None),
        (THIN, Some(b"tampered thin package")),
        ("https://evil.test/desktop/stable/1.0.0/thin.txt", Some(BYTES)),
    ];
    for (path, thin) in cases {
        let url = if path.starts_with('/') {
            format!("{{a}}{path}")
        } else {
            path.to_string()
        };
        let server = thin_release(CEF, &url, thin);
        let release = check(&thin_feed(&server, Some(CEF)))
            .await
            .expect("checked")
            .expect("newer");
        assert_eq!(
            release.artifact,
            Prepared::Verified {
                bytes: BYTES.to_vec(),
                url: format!("{}{FILE}", server.address),
                thin: false
            },
            "{path} {thin:?}"
        );
        assert_eq!(server.hits(FILE), 1);
    }
}

/// When the full package fails too, the check fails as it always has.
#[tokio::test]
async fn a_thin_and_a_full_package_that_both_fail_fail_the_check() {
    let server = serve(|address| {
        let body = serde_json::json!({
            "version": "1.0.0",
            "platforms": { "test": { "url": format!("{address}{FILE}"), "signature": SIGNATURE.trim() } },
            "thin": { "test": { "url": format!("{address}{THIN}"), "signature": SIGNATURE.trim(), "cef": CEF } }
        });
        vec![
            (LATEST.into(), 200, body.to_string().into_bytes()),
            (FILE.into(), 200, b"tampered".to_vec()),
            (THIN.into(), 200, b"tampered".to_vec()),
        ]
    });
    let failure = check(&thin_feed(&server, Some(CEF))).await.expect_err("both tampered");
    assert_eq!(failure.code, "verification_failed");
    assert_eq!((server.hits(THIN), server.hits(FILE)), (1, 1));
}

/// The ready toast (`Snapshot::toast_offer`) from a real check: offered once the release is verified and in the
/// cache, gone after Not now while the same version stays ready, and offered again for the next launch.
#[tokio::test]
async fn a_verified_release_is_offered_in_the_toast_until_not_now() {
    let server = release(BYTES);
    let scratch = Scratch::new();
    let feed = feed(&server, "0.9.0", Mode::Install, Some(&scratch));
    let mut coordinator = crate::Coordinator::of(App::Desktop, "0.9.0".into(), None, 0);
    assert!(coordinator.begin(crate::Trigger::Manual, 0));
    assert_eq!(coordinator.snapshot.toast_offer(), None);
    let found = check(&feed).await.map(|release| release.map(|release| release.version));
    coordinator.finish(found, 0, 0);
    assert_eq!(coordinator.snapshot.toast_offer(), Some("1.0.0"));
    coordinator.defer();
    assert!(coordinator.begin(crate::Trigger::Manual, crate::THROTTLE_MS));
    assert_eq!(coordinator.snapshot.toast_offer(), None);
    let found = fetch_channel(&feed, "0.9.0", Some("1.0.0"), Channel::of("0.9.0"))
        .await
        .map(|release| release.map(|release| release.version));
    coordinator.finish(found, crate::THROTTLE_MS, 0);
    assert_eq!(coordinator.snapshot.ready_version.as_deref(), Some("1.0.0"));
    assert_eq!(coordinator.snapshot.toast_offer(), None);
    // The next launch: the cached, verified release is offered again without another download.
    let mut next = crate::Coordinator::of(App::Desktop, "0.9.0".into(), None, 0);
    assert!(next.begin(crate::Trigger::Launch, 0));
    next.finish(
        check(&feed).await.map(|release| release.map(|release| release.version)),
        0,
        0,
    );
    assert_eq!(next.snapshot.toast_offer(), Some("1.0.0"));
    assert_eq!(server.hits(FILE), 1);
}

#[tokio::test]
async fn a_bad_signature_is_refused() {
    let server = release(b"tampered update");
    let failure = check(&feed(&server, "0.9.0", Mode::Install, None))
        .await
        .expect_err("tampered bytes");
    assert_eq!(failure.code, "verification_failed");
    // A manifest that relabels the signed file as another version is refused too.
    let relabeled = serve(|address| {
        vec![
            (LATEST.into(), 200, manifest("2.0.0", &format!("{address}{FILE}"))),
            (FILE.into(), 200, BYTES.to_vec()),
        ]
    });
    let failure = check(&feed(&relabeled, "0.9.0", Mode::Install, None))
        .await
        .expect_err("relabeled");
    assert_eq!(failure.code, "verification_failed");
}

#[tokio::test]
async fn the_same_or_an_older_version_is_ignored_and_clears_the_cache() {
    let server = release(BYTES);
    let scratch = Scratch::new();
    Cache::new(scratch.0.clone())
        .save(
            &Artifact {
                version: "1.0.0".into(),
                target: "test".into(),
                url: "u".into(),
                signature: "s".into(),
            },
            BYTES,
        )
        .expect("staged");
    for installed in ["1.0.0", "1.0.1"] {
        assert!(
            check(&feed(&server, installed, Mode::Install, Some(&scratch)))
                .await
                .expect("checked")
                .is_none()
        );
    }
    assert_eq!(server.hits(FILE), 0);
    assert!(!scratch.0.join("artifact").exists());
}

#[tokio::test]
async fn a_completed_download_is_reused_after_a_restart() {
    let server = release(BYTES);
    let scratch = Scratch::new();
    for _ in 0..2 {
        let release = check(&feed(&server, "0.9.0", Mode::Install, Some(&scratch)))
            .await
            .expect("checked")
            .expect("newer");
        assert!(matches!(release.artifact, Prepared::Verified { ref bytes, .. } if bytes == BYTES));
    }
    assert_eq!(server.hits(FILE), 1);
}

#[tokio::test]
async fn announce_mode_offers_the_file_without_downloading_it() {
    let server = release(BYTES);
    let release = check(&feed(&server, "0.9.0", Mode::Announce, None))
        .await
        .expect("checked")
        .expect("newer");
    assert_eq!(
        release.artifact,
        Prepared::Announced {
            url: format!("{}{FILE}", server.address)
        }
    );
    assert_eq!(server.hits(FILE), 0);
}

#[tokio::test]
async fn a_file_outside_the_manifests_folder_is_refused() {
    for url in [
        "https://evil.test/desktop/stable/1.0.0/update.txt".to_string(),
        "{a}/desktop-gpui/stable/1.0.0/update.txt".into(),
        "{a}/desktop/stable/../beta/x".into(),
        // Encoded or trailing dot segments: the client resolves them before it fetches.
        "{a}/desktop/stable/%2e%2e/beta/x".into(),
        "{a}/desktop/stable/.%2E/beta/x".into(),
        "{a}/desktop/stable/..".into(),
    ] {
        let server = serve(|address| vec![(LATEST.into(), 200, manifest("1.0.0", &url.replace("{a}", address)))]);
        let failure = check(&feed(&server, "0.9.0", Mode::Install, None))
            .await
            .expect_err(&url);
        assert_eq!(failure.code, "invalid_download_origin", "{url}");
    }
}

#[tokio::test]
async fn a_missing_feed_or_a_redirect_is_not_reported_as_unreachable() {
    for status in [404, 302, 403, 503] {
        let server = serve(|_| vec![(LATEST.into(), status, Vec::new())]);
        let failure = check(&feed(&server, "0.9.0", Mode::Install, None))
            .await
            .expect_err("no release");
        assert_eq!(failure.code, "release_not_found", "{status}");
        assert!(!failure.retryable);
    }
    let socket = tokio::net::TcpSocket::new_v4().expect("socket");
    socket.bind("127.0.0.1:0".parse().expect("address")).expect("bind");
    let address = format!("http://{}", socket.local_addr().expect("address"));
    let closed = Server {
        address,
        hits: Arc::default(),
        agents: Arc::default(),
    };
    let failure = check(&feed(&closed, "0.9.0", Mode::Install, None))
        .await
        .expect_err("closed port");
    assert_eq!(failure.code, "network");
    assert!(failure.retryable);
}

#[tokio::test]
async fn a_platform_without_a_signed_file_is_not_offered() {
    let server = serve(|_| vec![(LATEST.into(), 200, br#"{"version":"1.0.0","platforms":{}}"#.to_vec())]);
    assert!(
        check(&feed(&server, "0.9.0", Mode::Install, None))
            .await
            .expect("checked")
            .is_none()
    );
}

/// A beta build reads the beta feed and the stable feed. Each feed checks its own files with its
/// own key and under its own folder: the stable release verifies only with the stable feed's key.
#[tokio::test]
async fn each_feed_checks_its_files_with_its_own_key_and_folder() {
    const NEXT: &str = include_str!("../../fixtures/next.pub");
    const BETA: &str = "/desktop-oss/beta/latest.json";
    let server = serve(|address| {
        vec![
            (
                BETA.into(),
                200,
                manifest(
                    "0.9.0-beta.5",
                    &format!("{address}/desktop-oss/beta/0.9.0-beta.5/update.txt"),
                ),
            ),
            (LATEST.into(), 200, manifest("1.0.0", &format!("{address}{FILE}"))),
            (FILE.into(), 200, BYTES.to_vec()),
        ]
    });
    let installed = "0.9.0-beta.5";
    let at = |path: &str, key: &str| Feed {
        endpoint: format!("{}{path}", server.address),
        pubkey: key.into(),
        ..feed(&server, installed, Mode::Install, None)
    };
    // The beta feed trusts another key: the stable release still verifies, with the stable feed's key.
    let (beta, stable) = (at(BETA, NEXT), at(LATEST, KEY));
    let feeds = [(Channel::Beta, &beta), (Channel::Stable, &stable)];
    let release = fetch_newest(&feeds, installed, None, Some(Channel::Beta))
        .await
        .expect("checked")
        .expect("the newer stable");
    assert_eq!(release.version, "1.0.0");
    assert!(matches!(release.artifact, Prepared::Verified { .. }));
    // With the beta feed's key on the stable feed, the same file is refused.
    let (beta, stable) = (at(BETA, KEY), at(LATEST, NEXT));
    let feeds = [(Channel::Beta, &beta), (Channel::Stable, &stable)];
    let failure = fetch_newest(&feeds, installed, None, Some(Channel::Beta))
        .await
        .expect_err("the wrong key");
    assert_eq!(failure.code, "verification_failed");
    // A stable manifest that points into the beta folder is refused: a file must be under its own feed's folder.
    let crossed = serve(|address| {
        vec![(
            LATEST.into(),
            200,
            manifest("1.0.0", &format!("{address}/desktop-oss/beta/1.0.0/update.txt")),
        )]
    });
    let stable = Feed {
        endpoint: format!("{}{LATEST}", crossed.address),
        ..feed(&crossed, installed, Mode::Install, None)
    };
    let failure = fetch_newest(&[(Channel::Stable, &stable)], installed, None, Some(Channel::Beta))
        .await
        .expect_err("outside the folder");
    assert_eq!(failure.code, "invalid_download_origin");
}

/// A beta feed that refuses the request, beside a stable feed at the installed version: up to date, and the
/// refusal's status is in the message when it is the answer.
#[tokio::test]
async fn a_refused_beta_feed_beside_an_answering_stable_feed_is_up_to_date() {
    const BETA: &str = "/desktop-oss/beta/latest.json";
    let server = serve(|address| {
        vec![
            (BETA.into(), 401, b"{}".to_vec()),
            (LATEST.into(), 200, manifest("1.0.0", &format!("{address}{FILE}"))),
        ]
    });
    let at = |path: &str| Feed {
        endpoint: format!("{}{path}", server.address),
        ..feed(&server, "1.0.0", Mode::Install, None)
    };
    let (beta, stable) = (at(BETA), at(LATEST));
    let feeds = [(Channel::Beta, &beta), (Channel::Stable, &stable)];
    assert!(
        fetch_newest(&feeds, "1.0.0", None, Some(Channel::Beta))
            .await
            .expect("up to date")
            .is_none()
    );
    let failure = fetch_newest(&feeds[..1], "1.0.0", None, Some(Channel::Beta))
        .await
        .expect_err("the beta feed alone");
    assert_eq!(failure.code, "release_not_found");
    assert!(failure.message.contains("(HTTP 401)"), "{}", failure.message);
}

/// The `User-Agent` has the installed version, the platform and the channel, and nothing else.
#[test]
fn the_user_agent_names_the_version_the_platform_and_the_channel() {
    assert_eq!(
        user_agent("0.12.0-beta.1", "darwin-aarch64", Channel::Beta),
        "nexus-desktop/0.12.0-beta.1 (darwin-aarch64; beta)"
    );
    assert_eq!(
        user_agent("0.11.4", "linux-x86_64", Channel::Stable),
        "nexus-desktop/0.11.4 (linux-x86_64; stable)"
    );
}

/// The manifest request and the update file's request both carry it, with this computer's platform.
#[tokio::test]
async fn the_manifest_and_the_download_carry_the_user_agent() {
    let server = release(BYTES);
    let feed = Feed {
        channel: Channel::Beta,
        ..feed(&server, "0.9.0", Mode::Install, None)
    };
    check(&feed).await.expect("checked").expect("a newer release");
    let platform = crate::manifest::target().unwrap_or("unknown");
    let expected = Some(format!("nexus-desktop/0.9.0 ({platform}; beta)"));
    assert_eq!(server.agents(LATEST), vec![expected.clone()]);
    assert_eq!(server.agents(FILE), vec![expected]);
}

/// Each feed of a check names its own channel: a beta build reads the beta feed and the stable one.
#[tokio::test]
async fn each_feed_names_its_own_channel() {
    const BETA: &str = "/desktop-oss/beta/latest.json";
    let server = serve(|address| {
        vec![
            (
                BETA.into(),
                200,
                manifest("0.9.0-beta.5", &format!("{address}/old/update.txt")),
            ),
            (
                LATEST.into(),
                200,
                manifest("0.9.0-beta.5", &format!("{address}{FILE}")),
            ),
        ]
    });
    let installed = "0.9.0-beta.5";
    let at = |path: &str, channel| Feed {
        channel,
        endpoint: format!("{}{path}", server.address),
        ..feed(&server, installed, Mode::Install, None)
    };
    let (beta, stable) = (at(BETA, Channel::Beta), at(LATEST, Channel::Stable));
    let feeds = [(Channel::Beta, &beta), (Channel::Stable, &stable)];
    fetch_newest(&feeds, installed, None, Some(Channel::Beta))
        .await
        .expect("up to date");
    let platform = crate::manifest::target().unwrap_or("unknown");
    let agent = |channel: &str| Some(format!("nexus-desktop/{installed} ({platform}; {channel})"));
    assert_eq!(server.agents(BETA), vec![agent("beta")]);
    assert_eq!(server.agents(LATEST), vec![agent("stable")]);
}

/// A version a header cannot carry costs the request its `User-Agent`, not the check.
#[tokio::test]
async fn a_version_a_header_cannot_carry_does_not_stop_the_check() {
    let server = release(BYTES);
    let installed = "0.9.0\n";
    let feed = feed(&server, installed, Mode::Install, None);
    assert!(feed.agent().is_none());
    // The manifest is read, and the request carried no agent.
    super::manifest(&feed.client, &feed.endpoint, feed.agent().as_ref())
        .await
        .expect("the manifest");
    assert_eq!(server.agents(LATEST), vec![None]);
}
