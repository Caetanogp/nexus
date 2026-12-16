//! Gateway's model catalogue route.
//!
//! Each path is named once here. The caller sends the call with its own transport.

/// `GET`: every model, including the ones Gateway no longer supports.
pub const ALL: &str = "/v1/models?status=all";
/// `GET`: only the models Gateway supports.
pub const SUPPORTED: &str = "/v1/models?status=supported";
