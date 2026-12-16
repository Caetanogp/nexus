use std::{borrow::Cow, time::Duration};

#[cfg(feature = "grok")]
use super::PlanUsageParser;
use super::{PermissionMode, Profile, SessionOpen, Steering, Value};

/// Which ACP features the driver may use for a profile.
pub enum ProfileKind {
    /// Standard ACP. The agent manages its settings. Nexus collects no usage.
    Generic,
    /// A built-in harness collects turn usage and can supply protocol extensions.
    BuiltIn {
        meta: fn(PermissionMode, SessionOpen, &crate::mcp_servers::AppServers, Option<&str>) -> Value,
        #[cfg(feature = "grok")]
        plan_usage: Option<PlanUsageParser>,
    },
}

impl Profile {
    /// A standard ACP peer with an owned display name and no vendor hooks.
    pub fn generic(name: String) -> Self {
        Self {
            kind: ProfileKind::Generic,
            steering: Steering::None,
            name: Cow::Owned(name),
            sign_in: None,
            subscription_auth: None,
            sign_in_help: Cow::Borrowed("Sign in with the agent outside Nexus"),
            gateway_provider: None,
            app_http: None,
            modes: None,
            auto: None,
            reports_auto_offered: false,
            levels: None,
            tool_presentation: None,
            mcp_tool_name: None,
            mcp_tool_output: None,
            tool_session_failure: None,
            wait_for_tool_kind: false,
            mcp_result_wrapper: None,
            own_turn_quiet: Duration::ZERO,
        }
    }

    pub(super) fn is_generic(&self) -> bool {
        matches!(self.kind, ProfileKind::Generic)
    }

    pub(super) fn collects_usage(&self) -> bool {
        matches!(self.kind, ProfileKind::BuiltIn { .. })
    }

    #[cfg(feature = "grok")]
    pub(super) fn plan_usage(&self) -> Option<PlanUsageParser> {
        match self.kind {
            ProfileKind::Generic => None,
            ProfileKind::BuiltIn { plan_usage, .. } => plan_usage,
        }
    }
}
