//! The notice Nexus posts for desktop users: one small public file, `desktop/stable/notice.json` on
//! downloads.nexus.inc, read apart from the updater. It reaches a build whose updates are stuck, because it needs no
//! feed, no key, no sign-in and no Gateway. It is in the stable folder because the downloads service serves that folder
//! without a credential: every other path under `desktop/` answers 401. The workflow `desktop-notice.yml` writes it,
//! and `packaging/notice.py` checks it first.
//!
//! ```json
//! { "message": "…", "url": "https://nexus.inc/download", "min_version": "0.11.4", "channels": ["beta"] }
//! ```
//!
//! - `message`: one line, at most [`MAX_MESSAGE`] characters. Required.
//! - `url`: where the Download button goes, on nexus.inc, a subdomain of it, or this repository's releases. Without
//!   it, the channel's download page.
//! - `min_version`: the notice is only for builds below it, and says that they must be updated.
//! - `channels`: the channels it is for, of `stable` and `beta`. Without it, every channel. The retired name `internal`
//!   is skipped, so an older notice that lists it still reads. A notice that lists only `internal` still reads, and shows to no build.
//!
//! A missing file, or one that breaks any rule above, shows nothing. Other fields are ignored, so a later field does
//! not hide the notice from older builds.

use semver::Version;
use serde_json::Value;

use crate::{BETA_DOWNLOAD_PAGE, Channel, DOWNLOAD_PAGE};

/// Where the notice is published.
pub const URL: &str = "https://downloads.nexus.inc/desktop/stable/notice.json";
/// The longest message, in characters: one line at the foot of the window.
pub const MAX_MESSAGE: usize = 280;
/// The largest file read, in bytes.
pub const MAX_BYTES: usize = 16 * 1024;

/// The notice as published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub message: String,
    pub url: Option<String>,
    pub min_version: Option<Version>,
    /// Empty for every channel, unless [`Self::retired_only`].
    pub channels: Vec<Channel>,
    /// The file lists only retired channel names: it is for no build.
    pub retired_only: bool,
}

/// What a build shows: the text, where Download goes, and whether the build must be updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    pub url: String,
    pub required: bool,
}

impl Notice {
    /// The notice in `body`, or None when the file breaks a rule.
    pub fn parse(body: &str) -> Option<Self> {
        if body.len() > MAX_BYTES {
            return None;
        }
        let value: Value = serde_json::from_str(body).ok()?;
        let object = value.as_object()?;
        let message = object.get("message")?.as_str()?.trim();
        if message.is_empty() || message.chars().count() > MAX_MESSAGE || message.chars().any(char::is_control) {
            return None;
        }
        let url = match object.get("url") {
            None | Some(Value::Null) => None,
            Some(url) => Some(url.as_str().filter(|url| allowed(url))?.to_string()),
        };
        let min_version = match object.get("min_version") {
            None | Some(Value::Null) => None,
            Some(version) => Some(Version::parse(version.as_str()?.trim_start_matches('v')).ok()?),
        };
        let mut retired_only = false;
        let channels = match object.get("channels") {
            None | Some(Value::Null) => Vec::new(),
            Some(channels) => {
                let channels = channels.as_array()?;
                let known = channels
                    .iter()
                    .filter_map(|channel| match channel.as_str()? {
                        "stable" => Some(Some(Channel::Stable)),
                        "beta" => Some(Some(Channel::Beta)),
                        // Retired: skipped, not an error.
                        "internal" => Some(None),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                // Any other name breaks the rule: the notice shows nothing.
                if known.len() != channels.len() {
                    return None;
                }
                let known: Vec<Channel> = known.into_iter().flatten().collect();
                // Only retired names: no build is in the audience, and an empty list would mean every build.
                retired_only = known.is_empty() && !channels.is_empty();
                known
            }
        };
        Some(Self {
            message: message.to_string(),
            url,
            min_version,
            channels,
            retired_only,
        })
    }

    /// What a build of `installed` shows, on the channels it is on: the build's own and the one its updater reads. None when the notice is not for it.
    pub fn shown(&self, installed: &str, on: &[Channel]) -> Option<Shown> {
        if self.retired_only {
            return None;
        }
        if !self.channels.is_empty() && !on.iter().any(|channel| self.channels.contains(channel)) {
            return None;
        }
        let required = match &self.min_version {
            None => false,
            Some(min) => {
                // A build whose version does not parse cannot be compared: it is told to update.
                if Version::parse(installed).is_ok_and(|installed| installed >= *min) {
                    return None;
                }
                true
            }
        };
        let text = match &self.min_version {
            Some(min) if required => {
                format!(
                    "This version of Nexus ({installed}) must be updated to {min} or later. {}",
                    self.message
                )
            }
            _ => self.message.clone(),
        };
        let beta = Channel::of(installed) == Some(Channel::Beta);
        let url = self
            .url
            .clone()
            .unwrap_or_else(|| (if beta { BETA_DOWNLOAD_PAGE } else { DOWNLOAD_PAGE }).to_string());
        Some(Shown { text, url, required })
    }
}

/// Whether the Download button may open `url`: https, no user name or port, and a host of Nexus's, or this
/// repository's pages on GitHub. The Gateway's notices (`apps/desktop/src/services/client_notices.rs`) follow the same rule.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
    {
        return false;
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return false;
    }
    host == "nexus.inc"
        || host.ends_with(".nexus.inc")
        || (host == "github.com" && (path == "/nexus-xyz/nexus" || path.starts_with("/nexus-xyz/nexus/")))
}

/// What a read of the notice found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    /// The file, which may still break a rule.
    Body(String),
    /// No file, or an answer that is not a success: show nothing.
    Missing,
    /// The network failed: keep what was shown.
    Unreachable,
}

/// Read the notice at `url` with the updater's client (no redirects), under a deadline.
#[cfg(feature = "net")]
pub async fn read(client: &reqwest::Client, url: &str) -> Read {
    let read = async {
        let Ok(response) = client.get(url).send().await else {
            return Read::Unreachable;
        };
        if !response.status().is_success() {
            return Read::Missing;
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_BYTES as u64)
        {
            return Read::Missing;
        }
        match response.bytes().await {
            Ok(bytes) if bytes.len() <= MAX_BYTES => {
                String::from_utf8(bytes.to_vec()).map_or(Read::Missing, Read::Body)
            }
            Ok(_) => Read::Missing,
            Err(_) => Read::Unreachable,
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), read)
        .await
        .unwrap_or(Read::Unreachable)
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
