use serde::{Deserialize, Serialize};

/// The reason a plan read returned no usage limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoReading {
    /// The probe found that the agent needs a plan sign-in.
    SignedOut,
    /// The agent uses an API key and has no plan limits.
    ApiKey,
    /// The installed build or platform does not support the usage read.
    Unsupported,
    /// The probe failed to read the plan or its limits. `PlanUsage::error` may be absent.
    /// This includes Antigravity auth errors without a sign-in prompt.
    Failed,
}

impl From<nexus_local_agents::ClaudeAuth> for NoReading {
    fn from(auth: nexus_local_agents::ClaudeAuth) -> Self {
        use nexus_local_agents::ClaudeAuth;
        match auth {
            ClaudeAuth::SignedOut => Self::SignedOut,
            ClaudeAuth::ApiKey => Self::ApiKey,
        }
    }
}
