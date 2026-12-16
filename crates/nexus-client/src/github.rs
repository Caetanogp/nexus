//! Gateway's GitHub routes: the organization's GitHub app and the repositories it can reach.
//!
//! Each path is named once here. The caller sends the call with its own transport.

/// `GET`: the organization's GitHub app, and whether it is installed.
pub const APP: &str = "/v1/github/app";
/// `GET`: the repositories the app can reach.
pub const REPOSITORIES: &str = "/v1/github/repositories";
