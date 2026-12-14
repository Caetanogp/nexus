//! The update channel a person picks in Settings › App, and the keys that check each feed.
//!
//! - **Stable** reads the stable feed only. **Beta** also reads the beta feed and takes the newer release
//!   ([`Channel::feeds`]).
//! - **Leaving the beta never installs an older version.** A beta build stays until a stable release is newer than it
//!   ([`crate::fetch_newest`]).
//! - **Staff choose like everyone.** No account decides which feed a build reads.
//! - **Each feed is checked with its own channel's keys** ([`Keys::of`]). Every release build carries the beta keys, so
//!   a stable build can check the beta feed once its person chooses it.

use crate::{Channel, Phase, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelChoice {
    Stable,
    Beta,
}

impl ChannelChoice {
    /// The stored name, `stable` or `beta`. Any other text is no choice.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "stable" => Some(Self::Stable),
            "beta" => Some(Self::Beta),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }

    /// The choice in force for a build of `installed`: the person's, else the build's own. A beta build
    /// follows the beta, and a stable build follows stable.
    pub fn of(chosen: Option<Self>, installed: &str) -> Self {
        chosen.unwrap_or(match Channel::of(installed) {
            Some(Channel::Beta) => Self::Beta,
            _ => Self::Stable,
        })
    }

    /// The choice to save at launch, when none is saved: a beta build saves the beta. Its person then
    /// stays on the beta after a stable release passes their build, until they choose stable.
    pub fn to_keep(chosen: Option<Self>, installed: &str) -> Option<Self> {
        let prerelease = matches!(Channel::of(installed), Some(Channel::Beta));
        (chosen.is_none() && prerelease).then_some(Self::Beta)
    }

    /// The channel this choice reads.
    pub fn channel(self) -> Channel {
        match self {
            Self::Stable => Channel::Stable,
            Self::Beta => Channel::Beta,
        }
    }

    /// The choice's name in Settings › App's menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
        }
    }

    /// The lines under Settings › App's Update channel, for a build of `installed`: when the choice takes effect, what
    /// the beta trades, and, for a beta build on stable, when it moves to stable.
    pub fn lines(self, installed: &str) -> Vec<String> {
        let mut lines = vec![
            "This computer switches channel at Nexus's next update check.".to_string(),
            "Beta gets new features first and updates more often, with more risk of bugs.".to_string(),
        ];
        if self == Self::Stable && Channel::of(installed) != Some(Channel::Stable) {
            lines.push(format!(
                "You move to stable at the next stable release newer than {installed}."
            ));
        }
        lines
    }

    /// The choice that Settings › App shows for `snapshot`. None where the choice does not apply: the updater is off, or
    /// `keys` cannot check both the beta and the stable feed.
    pub fn offered(snapshot: &Snapshot, chosen: Option<Self>, keys: Keys<'_>) -> Option<Self> {
        let installed = snapshot.installed_version.as_str();
        let build = Channel::of(installed);
        if snapshot.phase == Phase::Disabled {
            return None;
        }
        keys.of(Channel::Beta, build)?;
        keys.of(Channel::Stable, build)?;
        Some(Self::of(chosen, installed))
    }
}

/// The update keys a build carries. Each is the base64 of one or more minisign public key files, separated by
/// whitespace (`verify.rs`). The release workflow compiles them in.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys<'a> {
    /// The build's own channel's keys, `NEXUS_UPDATER_PUBKEY`. A stable build carries the stable keys here.
    pub own: Option<&'a str>,
    /// The stable feed's keys, `NEXUS_UPDATER_STABLE_PUBKEY`.
    pub stable: Option<&'a str>,
    /// The beta feed's keys, `NEXUS_UPDATER_BETA_PUBKEY`.
    pub beta: Option<&'a str>,
}

impl<'a> Keys<'a> {
    /// The keys that check `feed`'s files in a build of channel `build`. `None` means this build does not read `feed`.
    /// A feed is checked with its own channel's keys only. A stable build carries the stable keys as its own.
    /// The beta feed takes the beta keys.
    pub fn of(self, feed: Channel, build: Option<Channel>) -> Option<&'a str> {
        use Channel::{Beta, Stable};
        let present = |key: Option<&'a str>| key.map(str::trim).filter(|key| !key.is_empty());
        match (feed, build?) {
            (Stable, Beta) => present(self.stable),
            (Stable, Stable) => present(self.stable).or(present(self.own)),
            (Beta, Beta) => present(self.beta).or(present(self.own)),
            (Beta, Stable) => present(self.beta),
        }
    }
}

#[cfg(test)]
#[path = "choice_tests.rs"]
mod tests;
