//! The person's GitHub token grants the access GitHub gives it.
//! Desktop stores the token in its keychain. Its settings store only a hint.
//! Gateway uses the header for a repository access check and does not retain it.
//! The host and SSH provisioning paths sign in to GitHub CLI and configure git.
//! The agents can read and use that login because they run as the host's OS user.
//! With `NEXUS_CLOUD_GIT_CREDENTIAL` on, a machine that has a push grant gets no GitHub CLI sign-in: git asks the
//! host's helper, which gets a short-lived token from Gateway for each push (`nexus-host`'s `git_push`).
//! The person can also set GitHub variables in the host's `agent.env` by hand.

use super::*;

pub const KEYCHAIN_ACCOUNT: &str = "cloud-github";
pub const GH_TOKEN_ENV: &str = "GH_TOKEN";
pub const GITHUB_TOKEN_ENV: &str = "GITHUB_TOKEN";
pub const ENV_NAMES: [&str; 2] = [GH_TOKEN_ENV, GITHUB_TOKEN_ENV];
pub const TOKEN_HEADER: &str = "x-nexus-github-token";

pub(super) struct PersonGithub;

impl CredentialKind for PersonGithub {
    fn deliveries(&self) -> &'static [(Holder, Delivery)] {
        &[
            (Holder::Device, Delivery::Keychain(KEYCHAIN_ACCOUNT)),
            (Holder::Device, Delivery::Header(TOKEN_HEADER)),
            (Holder::Host, Delivery::Provision),
            (Holder::Host, Delivery::GhLogin),
            (Holder::Agent, Delivery::GhLogin),
        ]
    }

    fn custody(&self) -> Custody {
        Custody::DeviceOnly {
            keychain_account: KEYCHAIN_ACCOUNT,
        }
    }

    fn lifetime(&self) -> Lifetime {
        Lifetime::SetBy("GitHub")
    }

    fn terms(&self) -> Option<&'static str> {
        None
    }

    fn shape(&self) -> Option<fn(&str) -> bool> {
        None
    }
}
