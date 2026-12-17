//! The update decision on the versions Nexus for desktop actually ships: every published stable reaches the newest
//! stable, versions compare as numbers, and only `x.y.z` and `x.y.z-beta.N` name a channel.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A feed that announces one version and counts downloads.
struct Announces {
    version: Option<&'static str>,
    downloaded: AtomicUsize,
}

fn announces(version: Option<&'static str>) -> Announces {
    Announces {
        version,
        downloaded: AtomicUsize::new(0),
    }
}

impl Feed for Announces {
    type Candidate = ();
    type Prepared = ();
    async fn check(&self) -> Result<Option<Release<()>>, Failure> {
        Ok(self.version.map(|version| Release {
            version: version.into(),
            artifact: (),
        }))
    }
    async fn prepare(&self, _: Release<()>) -> Result<(), Failure> {
        self.downloaded.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// What a build of `installed` with `chosen` takes from a beta feed and a stable feed, read as `updates.rs` reads them.
async fn decide(
    installed: &str,
    chosen: Option<ChannelChoice>,
    beta: Option<&'static str>,
    stable: Option<&'static str>,
) -> Result<Option<String>, Failure> {
    let channel = ChannelChoice::of(chosen, installed).channel();
    let (beta, stable) = (announces(beta), announces(stable));
    let all = [(Channel::Beta, &beta), (Channel::Stable, &stable)];
    let feeds: Vec<_> = all
        .into_iter()
        .filter(|(served, _)| channel.feeds().contains(served))
        .collect();
    fetch_newest(&feeds, installed, None, Some(channel))
        .await
        .map(|release| release.map(|release| release.version))
}

/// Every stable version published since the GPUI app reads `<os>-<arch>-<format>`.
const SHIPPED_STABLE: [&str; 8] = [
    "0.11.2", "0.11.3", "0.11.4", "0.12.0", "0.13.0", "0.14.0", "0.15.0", "0.15.1",
];

#[tokio::test]
async fn every_shipped_stable_reaches_the_newest_stable_and_stops_there() {
    let newest = SHIPPED_STABLE[SHIPPED_STABLE.len() - 1];
    for installed in SHIPPED_STABLE {
        let expected = (installed != newest).then(|| newest.to_string());
        let got = decide(installed, None, Some("0.15.2-beta.8"), Some(newest)).await;
        assert_eq!(got, Ok(expected), "{installed} on stable");
    }
}

#[tokio::test]
async fn a_shipped_stable_becomes_ready_to_restart_from_the_launch_check() {
    for installed in &SHIPPED_STABLE[..SHIPPED_STABLE.len() - 1] {
        let mut c = Coordinator::new(installed.to_string(), None, 0);
        assert_eq!(c.snapshot.channel, Some(Channel::Stable));
        assert!(c.begin(Trigger::Launch, 0), "{installed} checks at launch");
        let found = decide(installed, None, None, Some("0.15.1")).await;
        c.finish(found, 0, 0);
        assert_eq!(c.snapshot.phase, Phase::Ready, "{installed}");
        assert_eq!(c.snapshot.toast_offer(), Some("0.15.1"), "{installed}");
    }
}

#[tokio::test]
async fn versions_compare_as_numbers_not_as_text() {
    for (installed, chosen, beta, stable, expected) in [
        ("0.15.9", None, None, Some("0.15.10"), Some("0.15.10")),
        ("0.9.0", None, None, Some("0.10.0"), Some("0.10.0")),
        ("0.15.10", None, None, Some("0.15.9"), None),
        (
            "0.15.2-beta.9",
            None,
            Some("0.15.2-beta.10"),
            Some("0.15.1"),
            Some("0.15.2-beta.10"),
        ),
        ("0.15.2-beta.10", None, Some("0.15.2-beta.9"), Some("0.15.1"), None),
        (
            "0.15.2-beta.99",
            None,
            Some("0.15.2-beta.100"),
            None,
            Some("0.15.2-beta.100"),
        ),
        // A beta of the next patch sorts above the stable it follows, and the stable of that patch passes it.
        (
            "0.15.1",
            Some(ChannelChoice::Beta),
            Some("0.15.2-beta.8"),
            Some("0.15.1"),
            Some("0.15.2-beta.8"),
        ),
        (
            "0.15.2-beta.8",
            None,
            Some("0.15.2-beta.8"),
            Some("0.15.2"),
            Some("0.15.2"),
        ),
        // Back on stable, a beta build keeps its version until a stable passes it.
        ("0.15.2-beta.8", Some(ChannelChoice::Stable), None, Some("0.15.1"), None),
        (
            "0.15.2-beta.10",
            Some(ChannelChoice::Stable),
            None,
            Some("0.15.2"),
            Some("0.15.2"),
        ),
    ] {
        let got = decide(installed, chosen, beta, stable).await;
        assert_eq!(
            got,
            Ok(expected.map(String::from)),
            "{installed} {chosen:?} {beta:?} {stable:?}"
        );
    }
    let mut stuck = Coordinator::new("0.15.9".into(), Some(Disabled::InvalidConfig), 0);
    stuck.latest("0.15.10");
    let manual = stuck.snapshot.manual.expect("a broken build offers the download page");
    assert_eq!(manual.latest_version.as_deref(), Some("0.15.10"));
}

#[test]
fn only_stable_and_numbered_beta_versions_name_a_channel() {
    for (version, channel) in [
        ("0.15.1", Some(Channel::Stable)),
        ("0.15.2-beta.8", Some(Channel::Beta)),
        ("0.15.2-beta.10", Some(Channel::Beta)),
        // A rehearsal publishes nothing, and its build updates from no feed.
        ("0.0.0-test.42", None),
        // The retired internal channel.
        ("0.13.0-internal.28", None),
        ("0.15.2-beta", None),
        ("0.15.2-beta.x", None),
        ("0.15.2-rc.1", None),
        // The tag's name is not a version: the build carries `x.y.z`.
        ("v0.15.1", None),
        ("", None),
    ] {
        assert_eq!(Channel::of(version), channel, "{version:?}");
    }
}

#[tokio::test]
async fn a_feed_that_names_a_tag_instead_of_a_version_is_refused() {
    let feed = announces(Some("v0.15.2"));
    let failure = fetch_channel(&feed, "0.15.1", None, Some(Channel::Stable))
        .await
        .expect_err("a tag name is no version");
    assert_eq!(failure.code, "invalid_release");
    assert_eq!(feed.downloaded.load(Ordering::SeqCst), 0);
}
