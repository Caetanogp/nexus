//! Gateway's guest chat routes: the free try before sign-in.
//!
//! Each path is named once here. The caller sends the call with its own transport.

/// `GET`: how many rounds this guest has used.
pub const STATUS: &str = "/v1/guest/chat";
/// `POST`: one guest message. Gateway answers with a stream of events.
pub const MESSAGES: &str = "/v1/guest/chat/messages";
