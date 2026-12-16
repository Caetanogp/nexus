//! One test binary for the crate, so it links once: a new test file needs its `mod` line below.

mod agent_detect_golden;
mod agent_launch_golden;
mod agent_sign_in_golden;
mod base_copies;
mod blocking;
mod client;
mod commit_trailer;
mod fence;
mod if_match;
mod mcp_contract;
mod rate_limit;
#[cfg(all(feature = "runner", unix))]
mod runner;
mod subscriptions;
