//! Who this build says it is to Gateway (`x-nexus-client`, `user-agent`), and the options every Gateway call from it
//! starts from. Plain values with no Gateway state, so the services that make their own calls can use them. `gateway`
//! re-exports them at their old paths.

use nexus_client::ClientOptions;

/// `x-nexus-client` on every Gateway call from this build: `desktop/<version>`, the desktop app's surface and this
/// build's own version ([`crate::channel::VERSION`], such as `0.11.0`). Gateway's desktop
/// revocations (`desktop_revoked.rs`), logs and metrics read it.
pub fn client() -> String {
    format!("desktop/{}", crate::channel::VERSION)
}

/// `user-agent` on this build's own HTTP calls: `nexus-desktop/<version>`.
pub fn user_agent() -> String {
    format!("nexus-desktop/{}", crate::channel::VERSION)
}

/// The options every Gateway call from this build starts from: [`client`] and [`user_agent`].
pub fn client_options(gateway: &str, token: Option<String>) -> ClientOptions {
    ClientOptions {
        api_key: token,
        client: Some(client()),
        user_agent: Some(user_agent()),
        ..ClientOptions::new(gateway)
    }
}
