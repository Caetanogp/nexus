//! Gateway's route for a person's instructions to every coding agent they run. The person's project instructions are
//! [`crate::projects::instructions`]. Each path is named once here. The caller sends the call with its own transport.

/// `GET`: the person's instructions (`{"text", "sha256", "version", "updatedAt"}`; version 0 and empty text for none).
/// `PUT` (`{"text": ...}`): replace them; empty clears them. With `If-Match: "<version>"`, only at that version (412
/// otherwise). A Gateway with the feature off answers 404.
pub const MINE: &str = "/v1/agent-instructions";

/// The most text one set of instructions holds, in bytes: Gateway's bound.
pub const MAX_BYTES: usize = 64 * 1024;
