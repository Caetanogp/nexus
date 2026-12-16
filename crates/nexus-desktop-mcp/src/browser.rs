//! The agent's browser server, `nexus_browser`: its tools, how a call names a tab, the JSON-RPC answers, and the stdio
//! process that relays each message to the app's socket ([`crate::app_socket`]). The app does the work: Nexus GPUI
//! on CEF (`desktop-gpui/src/side/browser/agent.rs`).
//!
//! The server is the app's own binary started with [`ARG`]. Its credential is one per agent run, and reaches it only
//! through its environment ([`ADDRESS`], [`TOKEN`]). Its relayed calls carry no `tools`, which sends them to the
//! session's browser.
//!
//! The JSON-RPC side is `nexus_workbench::browser_routing::server`'s, which a cloud machine's host serves too.

/// The server's launch for one run (`configuration`), its flag, variables, name and limits: `nexus_workbench`'s, which
/// the background service (nexus-host) gives its agents too.
pub use nexus_workbench::mcp_servers::{
    BROWSER as NAME, BROWSER_ADDRESS_VAR as ADDRESS, BROWSER_ARG as ARG, BROWSER_TOKEN_VAR as TOKEN,
    BROWSER_TOOL_TIMEOUT_SEC as TOOL_TIMEOUT_SEC, BROWSER_WAIT as WAIT, browser as configuration,
};

/// The tools, the tab a call names, the protocol and the answers: shared with a cloud machine's own browser.
pub use nexus_workbench::browser_routing::server::{
    content, handle, moves, protocol, refused, route, tool_definitions,
};

/// `--browser-mcp`: relays each bounded message on stdin, with the credential from the environment, to the app's
/// socket, and prints its answer. `None` when not started with [`ARG`]. `nexus_workbench`'s, which `nexus-host` serves
/// on a person's own server too.
pub use nexus_workbench::mcp_bridge::serve_browser as serve;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_the_persons_when_settings_names_it() {
        let (server, values) = configuration(&[], "/app", "127.0.0.1:4000", "tok").expect("the browser server");
        assert_eq!(server.args, [ARG]);
        assert_eq!(server.tool_timeout_sec, Some(TOOL_TIMEOUT_SEC));
        assert_eq!(values[NAME][TOKEN], "tok");
        assert!(configuration(&[server], "/app", "a", "t").is_none());
    }
}
