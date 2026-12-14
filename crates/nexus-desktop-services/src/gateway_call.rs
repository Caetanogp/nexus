//! The shapes of a Gateway call that the app's `gateway` and `backend` hand to models: its HTTP method and the
//! future its answer arrives on. Here, below both, so a model can name them without the app's Gateway client.

use serde_json::Value;

/// The HTTP method of a Gateway request (`Gateway::request` in the app).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

/// A Gateway call's answer, awaited on the UI's executor.
pub type Request = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + 'static>>;
/// A fresh call whose HTTP status remains available to capability-sensitive features.
pub type DetailedRequest = std::pin::Pin<Box<dyn std::future::Future<Output = nexus_client::Result<Value>> + 'static>>;
