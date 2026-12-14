//! Refusal messages for cloud sessions and machines on every host.

include!(concat!(env!("OUT_DIR"), "/cloud_start_refusals.rs"));

/// The words used for a start on this computer, including a cloud subsession.
pub fn start_refusal(status: u16, code: Option<&str>) -> &'static str {
    refusal(status, code.unwrap_or_default()).unwrap_or(match status {
        404 => "Cloud starts aren't available here. Pick another project or ask an admin.",
        _ => "The cloud session could not start. Try again or contact Nexus support.",
    })
}

/// The refusal words used by starts and the wake progress line.
pub fn refusal(status: u16, code: &str) -> Option<&'static str> {
    if let Some(code) = CloudStartRefusal::from_code(code) {
        return Some(refusal_words(code));
    }
    match status {
        401 => Some("Sign in to Nexus again to start a cloud session."),
        403 => Some("Your role in this organization can't use cloud machines."),
        429 => Some("Cloud starts are busy right now. Try again in a moment."),
        500..=599 => Some("Cloud machines are having trouble right now. Try again later."),
        _ => None,
    }
}

fn refusal_words(code: CloudStartRefusal) -> &'static str {
    use CloudStartRefusal::*;

    match code {
        AgentModelMismatch => "This model runs on a different agent. Pick that agent or choose another model.",
        AgentRetired => "This agent has been retired. Pick another agent.",
        AgentsSecretRefused => "This sign-in can't start cloud sessions. Sign in to Nexus with your account.",
        AgentSessionToken => "An agent's sign-in can't start cloud sessions. Sign in to Nexus with your account.",
        AmbiguousLocalDevice => "Several of your computers can run this session. Pick one to continue.",
        AssistantProofRefused => "The Assistant can't start this session. Start it from the Nexus app.",
        BrowserNotReady => "The cloud machine's browser is still starting. Try again in a moment.",
        BudgetExceeded => "Your cloud budget or hours can't cover this start. Ask an admin for help.",
        CliTooOld => "Your Nexus CLI needs an update. Update it and try again.",
        ClientConcurrencyLimit => "Too many requests from this app are still running. Wait a moment and try again.",
        ClientRevoked => "This app's Nexus sign-in has been revoked. Sign in from a different Nexus app.",
        ClientScope => "This app's sign-in cannot start cloud sessions. Sign in from the Nexus desktop app.",
        CloudBusy => "Cloud machines are busy right now. Wait a few minutes and try again.",
        CloudDailyStarts => "You reached today's limit of cloud starts. Try again tomorrow.",
        CloudFeatureUnsupported => "Your organization's cloud can't run this machine. Ask an admin for help.",
        CloudMachineLimit => "You reached your limit of cloud machines. Archive a cloud session first.",
        CloudNotEnabled => "Cloud machines aren't turned on here yet. Ask an admin if you need one.",
        CloudProviderError => "The cloud machine couldn't start. Try again in a moment.",
        CloudRefused => "Nexus couldn't create the cloud machine. Try again or contact Nexus support.",
        CloudStopped => "New cloud machines are paused. Try again later.",
        CloudTrialBusy => "Every free cloud machine is in use. Try again in a few minutes.",
        CloudTrialLimit => "Your trial is at its cloud machine limit. Archive a cloud session or try later.",
        CloudUnavailable => "Cloud machines aren't available on this Nexus yet.",
        ConcurrencyLimit => "Your organization has too many requests in progress. Wait and try again.",
        Conflict => "The session or machine changed during the start. Try again.",
        ConnectionExpired => "Your GitHub connection expired. Reconnect it in Nexus and try again.",
        ConnectionRequired => "The chosen GitHub account isn't connected. Connect it or pick another.",
        ConnectorDisabled => "Your organization disabled GitHub connections. Ask an admin for access.",
        ConnectorNotOffered => "The GitHub connection is unavailable on this Nexus. Ask an admin for help.",
        CredentialConflict => "Nexus couldn't tell which sign-in to use. Sign in again and retry.",
        DatabaseBusy => "Nexus couldn't start the session. Try again in a moment.",
        DepthLimit => "This session can't start more nested subsessions. Continue the work here.",
        DesktopNotReady => "The cloud machine's desktop is not ready yet. Try again in a moment.",
        DesktopRevoked => "This desktop version can no longer connect to Nexus. Install the latest version.",
        DeviceNeedsLocal => "Choose a local session to use this computer, or clear your selection.",
        DeviceUnavailable => "This computer can't run your local session. Choose another or pick Cloud.",
        Draining => "Nexus is restarting. Try the cloud start again in a moment.",
        FanOutLimit => "Too many subsessions are running. Wait for one to finish or stop one.",
        Forbidden => "Your role can't use cloud machines. Ask an admin if you need one.",
        GatewayAccessDenied => "This Nexus doesn't serve your organization. Switch organizations and retry.",
        GithubConnectionRequired => "Connect GitHub in Nexus first, so the cloud can clone the project.",
        IdempotencyInProgress => "This start is already in progress. Wait a moment and check your sessions.",
        IdempotencyInterrupted => "The previous start was interrupted. Check your sessions before starting another.",
        IdempotencyKeyRequired => "Nexus could not identify this start request. Start a new session.",
        IdempotencyKeyReused => "This start was already sent with other settings. Start a new session.",
        IdempotencyResponseNotStored => {
            "Nexus can't tell if the last start worked. Check your sessions before retrying."
        }
        IdentityUnknown => "Nexus couldn't find this account. Sign in with your organization account.",
        IncompleteIdentityHeaders => {
            "Nexus could not identify your account from this request. Sign in again and retry."
        }
        InvalidAgent => "This agent can't run in the cloud. Pick another in the model menu.",
        InvalidCredential => "Your Nexus sign-in is no longer valid. Sign in again to start the session.",
        InvalidDevice => "Nexus could not identify the computer you picked. Pick it again from your computers.",
        InvalidEffort => "This effort level can't run in the cloud. Pick another in the model menu.",
        InvalidIdempotencyKey => "Nexus couldn't accept this start request. Start a new session.",
        InvalidLocation => "Nexus can't use this location. Choose Cloud or one of your computers.",
        InvalidModel => "This model can't run in the cloud. Pick another in the model menu.",
        InvalidOperatorGrant => "Nexus could not read the operator grant. Start from your own Nexus account.",
        InvalidPayer => "This payment option isn't available. Pick another in the model menu.",
        InvalidPermissionMode => "This permission mode can't run in the cloud. Choose another mode.",
        InvalidPort => "The cloud machine can't open this port. Ask an admin for help.",
        InvalidProject => "Nexus could not identify the selected project. Pick the project again.",
        InvalidPrompt => "The first message is empty or too long. Enter a shorter message and try again.",
        InvalidProxySignature => "Nexus could not verify the request through the web app. Sign in again and retry.",
        InvalidRepo => "Nexus couldn't identify this GitHub repository. Choose it again.",
        InvalidRequest => "Nexus couldn't read the start request. Review your settings and try again.",
        InvalidSessionId => "Nexus could not identify the session for this machine. Start a new session.",
        InvalidSshKey => "The cloud machine's secure connection failed. Try again or contact Nexus support.",
        InvalidStartedBy => "The parent session isn't available. Reopen it or start a new session.",
        InvalidUiSignature => "Nexus couldn't verify the web app's request. Reload and sign in again.",
        LocalHostAsleep => "The selected computer is asleep or offline. Wake it or choose another computer.",
        MachineGone => "The cloud machine ended before it could start. Start a new session.",
        MachineNotRunning => "The cloud machine is not running yet. Wait a moment and try again.",
        MachineTokenScope => "Use this machine's own session and choose a restricted permission mode.",
        MissingCredential => "Sign in to Nexus before starting a cloud session.",
        MixedIdentityHeaders => "Nexus received two sets of sign-in details. Sign in again and retry.",
        ModelComingSoon => "This model is not available yet. Pick another in the model menu.",
        ModelRequired => "Pick a model or agent in the model menu before starting the session.",
        ModuleKey => "This key only reaches models and connectors. Sign in to start a session.",
        NoLocalComputer => "No computer is set up to run your local sessions. Open Nexus on one or choose Cloud.",
        NoRunnerProvider => "Your organization has no cloud runner configured. Ask an admin to set one up.",
        NotAMember => "You're not in this organization. Switch organizations or ask for an invite.",
        NotFound => "The cloud start is unavailable. Pick another project or ask an admin.",
        NotInTeam => "You are not on the team selected for this session. Pick one of your teams.",
        NulInString => "The start contains an unsupported character. Edit the first message and try again.",
        OperatorGrantInvalid => "The operator grant is no longer valid. Ask the organization for a new grant.",
        OperatorHeaderRefused => "Sign in with the account that received the operator grant.",
        OperatorLogUnavailable => "Nexus can't accept operator starts right now. Try again later.",
        OperatorScope => "The operator grant does not allow cloud starts. Ask the organization for access.",
        Overloaded => "Nexus is handling too many requests. Wait a moment and try again.",
        PayerMismatch => "Use the parent's payment option for this subsession or leave it unset.",
        PayerUnsupported => "This payment option can't start here. Pick Nexus credits in the model menu.",
        PermissionModeAboveParent => "A subsession can't run above its parent's permission mode. Choose a lower one.",
        PaymentPastDue => "Your organization's payment is past due. Ask an owner for help.",
        PersonOnly => "A cloud session needs your own Nexus sign-in. Sign in and try again.",
        PersonalConnectorsBlocked => "Your organization blocks personal GitHub connections. Ask an admin for access.",
        PortReserved => "This port is reserved on cloud machines. Ask an admin for help.",
        ProjectArchived => "This project is archived. Pick an active project to start a cloud session.",
        ProjectHasNoRepos => "This project has no repositories yet. Add one on its page first.",
        ProjectIdUnsupported => "Projects are off on this Nexus. Start from a repository instead.",
        ProjectNotFound => "This project is gone or you lack access. Pick another or ask for access.",
        ProxySignatureRequired => {
            "Nexus could not verify this request through the web app. Open Nexus again and retry."
        }
        RateLimited => "You have made too many requests. Wait a moment and try again.",
        RepoAndProject => "Choose either a project or a repository to start this session.",
        RepoSetupUnavailable => "Nexus can't reach this repository. Check access for you and the Nexus GitHub App.",
        RequestBodyBudgetFull => "Nexus is busy receiving requests. Wait a moment and try again.",
        RequestTimeout => "Nexus did not receive the whole request in time. Check your connection and try again.",
        RequestTooLarge => "The start is too large. Shorten the message or remove attachments.",
        RoleRequired => "Your role can't start cloud sessions. Ask an admin for access.",
        RunnerEgressUnsupported => "Your organization's cloud can't apply its network rules. Ask an admin for help.",
        SandboxDirectFailed => "Nexus couldn't connect to the cloud machine. Wait a moment and retry.",
        SandboxNotReady => "The cloud machine is not ready yet. Try again in a moment.",
        SandboxRestoring => "The cloud machine is restoring its saved disk. Wait a moment and try again.",
        SandboxSecuring => "The cloud machine is setting up its secure connection. Wait a moment and try again.",
        SandboxStarting => "The cloud machine is still starting. Wait a moment and try again.",
        SnapshotDataExpired => "This machine's saved disk is no longer available. Start a new cloud session.",
        SshHostKeyUnavailable => "The cloud machine's secure connection is not ready. Try again in a moment.",
        StartOptionsNeedCloud => "This start's options need the cloud. Choose Cloud or clear those options.",
        Timeout => "Nexus didn't finish the start in time. Check your sessions before retrying.",
        TreeSpendCap => "These sessions reached their spending limit. Continue in an open session.",
        UiSignatureRequired => "Nexus could not verify the web app's request. Reload the app and retry.",
        UnknownModel => "Nexus does not recognize this model. Pick another in the model menu.",
        UnknownTeam => "Nexus could not find the selected team. Pick a different team.",
        UnsupportedCloudModel => "No cloud agent runs this model. Pick a different model or start a local session.",
        UpstreamError => "Nexus couldn't finish the start. Try again in a moment.",
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn every_contract_cloud_start_refusal_has_its_own_words() {
        let source = include_str!("../../../contract/cloud-start-refusals.json");
        let contract: serde_json::Value = serde_json::from_str(source).expect("Gateway contract");
        let mut messages = std::collections::BTreeMap::new();
        for path in ["/v1/sessions", "/v1/cloud/machines"] {
            let statuses = contract["paths"][path]["post"]["x-nexus-refusal-codes"]
                .as_object()
                .expect(path);
            for codes in statuses
                .values()
                .map(|codes| codes.as_array().expect("refusal codes by status"))
            {
                for code in codes {
                    let code = code.as_str().expect("refusal code");
                    let parsed = CloudStartRefusal::from_code(code).unwrap_or_else(|| panic!("missing code {code}"));
                    let message = refusal_words(parsed);
                    assert!((1..=85).contains(&message.chars().count()), "{code}: {message}");
                    if let Some(previous) = messages.insert(message, code) {
                        assert_eq!(previous, code, "{message}");
                    }
                }
            }
        }
        assert!(!messages.is_empty());
    }

    #[test]
    fn cloud_start_refusals_show_specific_words_and_fall_back_for_new_codes() {
        let refuse = |code: &str| start_refusal(409, Some(code));
        assert_eq!(
            refuse("github_connection_required"),
            "Connect GitHub in Nexus first, so the cloud can clone the project."
        );
        assert_eq!(
            refuse("tree_spend_cap"),
            "These sessions reached their spending limit. Continue in an open session."
        );
        assert_eq!(
            start_refusal(404, None),
            "Cloud starts aren't available here. Pick another project or ask an admin."
        );
        assert_eq!(
            refuse("future_refusal"),
            "The cloud session could not start. Try again or contact Nexus support."
        );
    }
}
