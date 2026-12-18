//! Optional, explicit Nexus work requests. No private chat transcript or target comes from the client.
use crate::{Board, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct ThreadTarget {
    pub enabled: bool,
    pub agent: Option<String>,
    pub repo: Option<String>,
    /// A local development Gateway can display its simulated state explicitly.
    #[serde(default)]
    pub sample: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ThreadSession {
    pub root: String,
    /// Only the starter can open and steer this session.
    pub id: Option<String>,
    pub card: Option<String>,
}

impl Board {
    pub async fn thread_target(&self) -> Result<ThreadTarget> {
        self.get(self.url(&["thread-sessions"], &[])).await
    }

    pub async fn thread_session(&self, root: &str) -> Result<Option<ThreadSession>> {
        #[derive(Deserialize)]
        struct Status {
            session: Option<ThreadSession>,
        }
        let status: Status = self
            .get(self.url(&["thread-sessions"], &[("root", Some(root))]))
            .await?;
        Ok(status.session)
    }

    /// Resolve the saved author's own message and its thread on the service.
    pub async fn request_turn(&self, message: &str) -> Result<ThreadSession> {
        self.send(&["thread-sessions"], &serde_json::json!({ "message": message }))
            .await
    }
}
