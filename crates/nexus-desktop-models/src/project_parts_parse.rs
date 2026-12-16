//! The project page's answers, read into shapes the page draws: member rows, secret names, the setup and its
//! versions. No UI, no calls.

use serde_json::Value;

use super::project_create::{MemberRole, Subject};
use super::project_store::SetupStatus;

/// One member row of a project (`GET /v1/projects/{id}/members`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub subject: Subject,
    pub id: String,
    pub role: MemberRole,
    /// A team's slug, shown when the organization's teams are not known.
    pub team_slug: Option<String>,
}

/// One project secret: its name and who changed it when. No route returns a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretRow {
    pub name: String,
    pub updated_by: Option<String>,
    pub updated_at: Option<String>,
}

/// A project's setup (`GET /v1/projects/{id}/setup`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub status: Option<SetupStatus>,
    pub current_version: Option<u64>,
    pub script: Option<String>,
    pub verified_version: Option<u64>,
    pub verified_commit: Option<String>,
    pub verified_at: Option<String>,
    pub failed_step: Option<String>,
    /// Gateway's code for why the check failed, when it sends one (`failedCode`).
    pub failed_code: Option<String>,
    /// When the current version was saved or checked: a running check's start.
    pub updated_at: Option<String>,
}

/// Why a setup check failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupFailure {
    /// Nexus's own GitHub connection (Settings › Cloud) is missing or cannot read the project's repositories, so the
    /// check never cloned them. The `gh` sign-in on a machine is a different connection.
    GithubConnection,
    /// A step of the script, or of the machine's start, failed.
    Step,
}

/// Gateway's code for [`SetupFailure::GithubConnection`].
pub const GITHUB_CONNECTION_CODE: &str = "github_connection_required";

/// The start of the step Gateway writes for [`SetupFailure::GithubConnection`] when it sends no code.
const GITHUB_CONNECTION_STEP: &str = "connect your github account so nexus can read";

impl Setup {
    /// Why the check failed, or None when it did not fail. Gateway's code wins; an older Gateway sends only its step.
    pub fn failure(&self) -> Option<SetupFailure> {
        if self.status != Some(SetupStatus::Failed) {
            return None;
        }
        let by_code = self.failed_code.as_deref() == Some(GITHUB_CONNECTION_CODE);
        let by_step = self
            .failed_step
            .as_deref()
            .is_some_and(|step| step.to_lowercase().starts_with(GITHUB_CONNECTION_STEP));
        Some(if by_code || by_step {
            SetupFailure::GithubConnection
        } else {
            SetupFailure::Step
        })
    }
}

/// One saved setup version (`GET /v1/projects/{id}/setup/versions`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub version: u64,
    pub created_by: String,
    pub created_at: String,
}

fn text(value: &Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn rows(value: &Value) -> &[Value] {
    value.get("data").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

pub fn parse_members(value: &Value) -> Vec<MemberRow> {
    rows(value)
        .iter()
        .filter_map(|row| {
            let subject = match text(row, "subjectKind").as_deref() {
                Some("team") => Subject::Team,
                Some("user") => Subject::Person,
                _ => return None,
            };
            Some(MemberRow {
                subject,
                id: text(row, "subjectId")?,
                role: match text(row, "role").as_deref() {
                    Some("admin") => MemberRole::Admin,
                    _ => MemberRole::Member,
                },
                team_slug: text(row, "teamSlug"),
            })
        })
        .collect()
}

/// The secrets, by name.
pub fn parse_secrets(value: &Value) -> Vec<SecretRow> {
    let mut secrets: Vec<SecretRow> = rows(value)
        .iter()
        .filter_map(|row| {
            Some(SecretRow {
                name: text(row, "name")?,
                updated_by: text(row, "updatedBy"),
                updated_at: text(row, "updatedAt"),
            })
        })
        .collect();
    secrets.sort_by(|a, b| a.name.cmp(&b.name));
    secrets
}

/// How many shared secrets the organization has.
pub fn count_secrets(value: &Value) -> usize {
    rows(value).len()
}

pub fn status_of(value: &str) -> Option<SetupStatus> {
    match value {
        "unknown" => Some(SetupStatus::Unknown),
        "verifying" => Some(SetupStatus::Verifying),
        "ok" => Some(SetupStatus::Ok),
        "failed" => Some(SetupStatus::Failed),
        _ => None,
    }
}

pub fn parse_setup(value: &Value) -> Setup {
    Setup {
        status: text(value, "status").as_deref().and_then(status_of),
        current_version: value.get("currentVersion").and_then(Value::as_u64),
        script: value.get("script").and_then(Value::as_str).map(str::to_string),
        verified_version: value.get("verifiedVersion").and_then(Value::as_u64),
        verified_commit: text(value, "verifiedCommit"),
        verified_at: text(value, "verifiedAt"),
        failed_step: text(value, "failedStep"),
        failed_code: text(value, "failedCode"),
        updated_at: text(value, "updatedAt"),
    }
}

/// The versions, newest first.
pub fn parse_versions(value: &Value) -> Vec<Version> {
    let mut versions: Vec<Version> = rows(value)
        .iter()
        .filter_map(|row| {
            Some(Version {
                version: row.get("version").and_then(Value::as_u64)?,
                created_by: text(row, "createdBy").unwrap_or_default(),
                created_at: text(row, "createdAt").unwrap_or_default(),
            })
        })
        .collect();
    versions.sort_by(|a, b| b.version.cmp(&a.version));
    versions
}

/// A secret's name as the Gateway takes it: upper case letters, digits and `_`, not starting with a digit.
pub fn secret_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_uppercase() || first == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn members_read_people_and_teams_and_skip_rows_without_a_kind() {
        let rows = parse_members(&json!({"data": [
            {"subjectKind": "user", "subjectId": "bob", "role": "admin"},
            {"subjectKind": "team", "subjectId": "t1", "teamSlug": "platform", "role": "member"},
            {"subjectKind": "robot", "subjectId": "x", "role": "member"}
        ]}));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].role, MemberRole::Admin);
        assert_eq!(rows[1].subject, Subject::Team);
        assert_eq!(rows[1].team_slug.as_deref(), Some("platform"));
    }

    #[test]
    fn the_setup_reads_each_status_and_the_failed_step() {
        let setup = parse_setup(&json!({"status": "failed", "currentVersion": 5, "verifiedVersion": 4,
            "failedStep": "pnpm db:migrate", "script": "pnpm i"}));
        assert_eq!(setup.status, Some(SetupStatus::Failed));
        assert_eq!(setup.current_version, Some(5));
        assert_eq!(setup.failed_step.as_deref(), Some("pnpm db:migrate"));
        for (word, status) in [
            ("unknown", SetupStatus::Unknown),
            ("verifying", SetupStatus::Verifying),
            ("ok", SetupStatus::Ok),
        ] {
            assert_eq!(parse_setup(&json!({ "status": word })).status, Some(status));
        }
    }

    #[test]
    fn a_missing_github_connection_is_its_own_failure_by_code_or_by_gateways_step() {
        let by_code = parse_setup(&json!({"status": "failed", "failedCode": "github_connection_required",
            "failedStep": "Anything"}));
        assert_eq!(by_code.failure(), Some(SetupFailure::GithubConnection));
        let by_step = parse_setup(&json!({"status": "failed",
            "failedStep": "Connect your GitHub account so Nexus can read this project's repositories"}));
        assert_eq!(by_step.failure(), Some(SetupFailure::GithubConnection));
        let step = parse_setup(&json!({"status": "failed", "failedStep": "pnpm db:migrate"}));
        assert_eq!(step.failure(), Some(SetupFailure::Step));
        assert_eq!(
            parse_setup(&json!({"status": "failed"})).failure(),
            Some(SetupFailure::Step)
        );
        let passed = parse_setup(&json!({"status": "ok", "failedCode": "github_connection_required"}));
        assert_eq!(passed.failure(), None, "only a failed check has a failure");
    }

    #[test]
    fn versions_come_newest_first_and_secrets_by_name() {
        let versions = parse_versions(&json!({"data": [{"version": 1}, {"version": 3}, {"version": 2}]}));
        assert_eq!(versions.iter().map(|v| v.version).collect::<Vec<_>>(), [3, 2, 1]);
        let secrets = parse_secrets(&json!({"data": [{"name": "REDIS_URL"}, {"name": "API_KEY"}]}));
        assert_eq!(secrets[0].name, "API_KEY");
    }

    #[test]
    fn secret_names_are_upper_case_digits_and_underscores() {
        assert!(secret_name_ok("SENTRY_DSN"));
        assert!(secret_name_ok("_X1"));
        assert!(!secret_name_ok("1X"));
        assert!(!secret_name_ok("sentry"));
        assert!(!secret_name_ok(""));
    }
}
