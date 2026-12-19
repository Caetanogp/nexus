//! A feed over HTTP: read a channel's `latest.json` and download one update file, with deadlines and failure codes.
//! Nexus GPUI checks its feed with these and verifies the bytes with [`crate::verify`].
//!
//! The client is the host's: it must not follow redirects, so a request never leaves the URL it was meant for.
//! TLS is reqwest's `rustls-no-provider` with aws-lc-rs installed by [`install_tls`].
use std::time::Duration;

use reqwest::header::{HeaderValue, USER_AGENT};
use semver::Version;

use crate::cache::{Artifact, Cache};
use crate::manifest::{Manifest, Platform, Thin};
use crate::{App, Channel, Failure, Release};

/// A manifest check's deadline (README, "Distribution").
pub const CHECK_DEADLINE: Duration = Duration::from_secs(35);
/// A download's deadline.
pub const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(10 * 60);
/// The largest update file accepted, as the cache's limit.
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// rustls' aws-lc-rs provider for the process, once, before the first client: reqwest is built with
/// `rustls-no-provider` (the apps' pin), which has none of its own. The same call as nexus-client's `install_tls`;
/// whichever runs first wins and the others are no-ops.
pub fn install_tls() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

/// A client for update feeds: no redirects, and a connect deadline.
pub fn client() -> Result<reqwest::Client, Failure> {
    install_tls();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| {
            Failure::new(
                "update_failed",
                format!("The update client could not start: {error}."),
                false,
            )
        })
}

fn network(message: &'static str) -> Failure {
    Failure::new("network", message, true)
}

/// The feed answered `status`. The status is in the message, so Settings tells a refused request (401, 403) from a
/// missing release (404) or an outage (5xx).
fn not_found(status: reqwest::StatusCode) -> Failure {
    Failure::new(
        "release_not_found",
        format!(
            "The update feed has no release for this channel, or it returned an error (HTTP {}). Nexus will check again later.",
            status.as_u16()
        ),
        false,
    )
}

/// The `User-Agent` of a request to a feed: `nexus-desktop/<version> (<os>-<arch>; <channel>)`, such as
/// `nexus-desktop/0.12.0-beta.1 (darwin-aarch64; beta)`. It names the installed version, the platform as the feed
/// names it (`manifest::target`) and the channel of the feed the request goes to, so the feeds' logs show how many
/// installs check each feed and which versions they run. Nothing else goes in it: no account, device or path.
pub fn user_agent(installed: &str, platform: &str, channel: Channel) -> String {
    let channel = match channel {
        Channel::Stable => "stable",
        Channel::Beta => "beta",
    };
    format!("nexus-desktop/{installed} ({platform}; {channel})")
}

fn get(client: &reqwest::Client, url: &str, agent: Option<&HeaderValue>) -> reqwest::RequestBuilder {
    let request = client.get(url);
    match agent {
        Some(agent) => request.header(USER_AGENT, agent.clone()),
        None => request,
    }
}

/// The channel's manifest at `url`. A 404 until a channel's first publish, a 403, a 5xx or a redirect is
/// `release_not_found`, not a network error.
pub async fn manifest(client: &reqwest::Client, url: &str, agent: Option<&HeaderValue>) -> Result<Manifest, Failure> {
    let read = async {
        let response = get(client, url, agent)
            .send()
            .await
            .map_err(|_| network("The update service could not be reached. Check your connection or try again. Nexus will retry automatically."))?;
        if !response.status().is_success() {
            return Err(not_found(response.status()));
        }
        let body = response
            .text()
            .await
            .map_err(|_| network("The update service could not be reached. Check your connection or try again. Nexus will retry automatically."))?;
        Manifest::parse(&body)
    };
    tokio::time::timeout(CHECK_DEADLINE, read)
        .await
        .map_err(|_| network("The update check timed out. Check your connection or try again."))?
}

/// Download `url`, calling `progress(received, total)` as bytes arrive. The bytes are not verified here: the caller
/// checks them with [`crate::verify::verify`] before keeping them.
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    agent: Option<&HeaderValue>,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, Failure> {
    let too_large = || Failure::new("update_failed", "The update is too large. Contact support.", false);
    let read = async {
        let mut response = get(client, url, agent)
            .send()
            .await
            .map_err(|_| network("The update service could not be reached. Check your connection or try again. Nexus will retry automatically."))?;
        if !response.status().is_success() {
            return Err(not_found(response.status()));
        }
        let total = response.content_length();
        if total.is_some_and(|total| total > MAX_BYTES) {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| network("The download stopped. Check your connection or try again."))?
        {
            if bytes.len() as u64 + chunk.len() as u64 > MAX_BYTES {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
            progress(bytes.len() as u64, total);
        }
        Ok(bytes)
    };
    tokio::time::timeout(DOWNLOAD_DEADLINE, read)
        .await
        .map_err(|_| network("The download timed out. Check your connection or try again."))?
}

/// What a feed does with a newer release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Download the update file and verify it: the host installs it on restart.
    Install,
    /// Only announce it: the host offers a download in the browser. For a platform that cannot replace itself yet
    /// (an unsigned macOS app).
    Announce,
}

/// A newer release, ready for the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prepared {
    /// The update file, verified against its signature and signed version. `thin` when it is the package without CEF
    /// (`manifest::Thin`), which installs only over the CEF it names.
    Verified { bytes: Vec<u8>, url: String, thin: bool },
    /// Where to download it. Not downloaded or verified here.
    Announced { url: String },
}

/// Progress for the host's snapshot: the version, bytes received, the total when known, and whether it is verifying.
pub type Progress = Box<dyn Fn(&str, u64, Option<u64>, bool) + Send + Sync>;

/// One app's feed for one channel, over HTTP, for [`crate::fetch_channel`].
pub struct Feed {
    pub client: reqwest::Client,
    pub app: App,
    /// The channel this feed belongs to: it names the feed in the requests' `User-Agent` ([`user_agent`]).
    pub channel: Channel,
    /// The channel's `latest.json`: `Channel::feed(app)`, or a local server in tests.
    pub endpoint: String,
    /// This computer's platform (`manifest::target`).
    pub target: String,
    /// The installed version. A manifest at or below it clears the cached download.
    pub installed: String,
    /// The update keys: the base64 of one or more minisign public key files, separated by whitespace.
    pub pubkey: String,
    pub mode: Mode,
    /// The installed CEF's id (`cef::Files::id`) when thin updates are on, `None` for the full package only. A thin
    /// package for the same CEF is downloaded instead of the full one; any failure to get it takes the full one.
    pub cef: Option<String>,
    /// Where a completed download is kept across launches.
    pub cache: Option<Cache>,
    pub progress: Progress,
}

impl Feed {
    /// The folder the manifest is in. An update file must be under it: a manifest cannot send the app anywhere
    /// else.
    fn folder(&self) -> &str {
        self.endpoint.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// Whether `url` is under [`Self::folder`], compared as the HTTP client will fetch it: the same scheme, host and
    /// port, no user name, and a path under the folder's after `..` and `%2e%2e` are resolved.
    fn in_folder(&self, url: &str) -> bool {
        let (Ok(feed), Ok(file)) = (reqwest::Url::parse(self.folder()), reqwest::Url::parse(url)) else {
            return false;
        };
        feed.origin() == file.origin()
            && file.username().is_empty()
            && file.password().is_none()
            && file
                .path()
                .starts_with(&format!("{}/", feed.path().trim_end_matches('/')))
    }

    /// The `User-Agent` of every request of this feed, a manifest or a file. A value a header cannot carry is left out,
    /// and the request goes without it.
    fn agent(&self) -> Option<HeaderValue> {
        let platform = crate::manifest::target().unwrap_or("unknown");
        HeaderValue::from_str(&user_agent(&self.installed, platform, self.channel)).ok()
    }
}

/// A newer release's update files: the full package, and the thin one when it fits the installed CEF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub full: Platform,
    pub thin: Option<Thin>,
}

impl Feed {
    /// The verified bytes of one update file: from the cache when it holds this file, else downloaded and checked
    /// against `signature` and `version`, then cached.
    async fn verified(&self, version: &str, url: &str, signature: &str) -> Result<Vec<u8>, Failure> {
        let artifact = Artifact {
            version: version.to_string(),
            target: self.target.clone(),
            url: url.to_string(),
            signature: signature.to_string(),
        };
        if let Some(bytes) = self
            .cache
            .as_ref()
            .and_then(|cache| cache.load(&artifact, &self.pubkey))
        {
            (self.progress)(version, bytes.len() as u64, Some(bytes.len() as u64), true);
            return Ok(bytes);
        }
        (self.progress)(version, 0, None, false);
        let bytes = download(&self.client, url, self.agent().as_ref(), |received, total| {
            (self.progress)(version, received, total, false)
        })
        .await?;
        (self.progress)(version, bytes.len() as u64, Some(bytes.len() as u64), true);
        crate::verify::verify(&bytes, signature, &self.pubkey, version)?;
        if let Some(cache) = &self.cache
            && let Err(error) = cache.save(&artifact, &bytes)
        {
            eprintln!("nexus-updates: could not save completed download: {error}");
        }
        Ok(bytes)
    }
}

impl crate::Feed for Feed {
    type Candidate = Candidate;
    type Prepared = Prepared;

    async fn check(&self) -> Result<Option<Release<Candidate>>, Failure> {
        let manifest = manifest(&self.client, &self.endpoint, self.agent().as_ref()).await?;
        let newer = matches!(
            (Version::parse(&manifest.version), Version::parse(&self.installed)),
            (Ok(remote), Ok(installed)) if remote > installed
        );
        if !newer {
            // Once the installed version catches up, the staged artifact is no longer needed.
            if let Some(cache) = &self.cache {
                let _ = cache.clear();
            }
            return Ok(None);
        }
        // A platform without a signed file is left out of the manifest: its people are not offered the update.
        let Some(full) = manifest.platform(&self.target).cloned() else {
            return Ok(None);
        };
        let thin = manifest.thin(&self.target, self.cef.as_deref()).cloned();
        Ok(Some(Release {
            version: manifest.version.clone(),
            artifact: Candidate { full, thin },
        }))
    }

    async fn prepare(&self, release: Release<Candidate>) -> Result<Prepared, Failure> {
        let Candidate { full, thin } = release.artifact;
        if !self.in_folder(&full.url) {
            return Err(Failure::new(
                "invalid_download_origin",
                "The update download address is invalid. Contact support.",
                false,
            ));
        }
        if self.mode == Mode::Announce {
            return Ok(Prepared::Announced { url: full.url });
        }
        // The thin package, when there is one for this CEF. Whatever goes wrong with it, the full package follows.
        if let Some(thin) = thin {
            let bytes = if self.in_folder(&thin.url) {
                self.verified(&release.version, &thin.url, &thin.signature).await
            } else {
                Err(Failure::new(
                    "invalid_download_origin",
                    "outside the feed's folder",
                    false,
                ))
            };
            match bytes {
                Ok(bytes) => {
                    return Ok(Prepared::Verified {
                        bytes,
                        url: thin.url,
                        thin: true,
                    });
                }
                Err(failure) => eprintln!(
                    "nexus-updates: the thin package for {} failed ({}: {}); downloading the full package",
                    release.version, failure.code, failure.message
                ),
            }
        }
        let bytes = self.verified(&release.version, &full.url, &full.signature).await?;
        Ok(Prepared::Verified {
            bytes,
            url: full.url,
            thin: false,
        })
    }
}

#[cfg(test)]
mod tests;
