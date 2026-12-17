//! Gateway's diagnostics routes: what the app reports about itself.
//!
//! Each path is named once here. The caller sends the call with its own transport.

/// `POST`: a person's feedback, or a crash report they chose to send.
pub const FEEDBACK: &str = "/v1/diagnostics/feedback";
/// `POST`: a page that failed to load in the app's frame.
pub const FRAME_FAILURES: &str = "/v1/diagnostics/frame-failures";
