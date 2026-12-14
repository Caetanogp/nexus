//! New project as Gateway writes, with no UI: what the dialog picks from, the steps one create sends, and the words for
//! each refusal. The Gateway makes a project, then takes its repositories and members one call each, so a create is
//! not atomic: each step keeps its own idempotency key, and a step that failed is tried again alone, with that key.
//! The projects model runs them (`project_writes.rs`).

use serde_json::{Value, json};

use crate::project_store::{ProjectSummary, offline};
use nexus_desktop_services::gateway_call::Verb;

/// Who a new project belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The organization's: its creator is its first admin.
    Company,
    /// Only the person's (`ownerKind: person`): it takes no members.
    Personal,
}

/// A repository the organization linked with the Nexus GitHub App (`GET /v1/github/repositories`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedRepo {
    /// The Gateway's key for it, `github:<id>`.
    pub key: String,
    /// `owner/name`.
    pub full_name: String,
    pub private: bool,
}

/// The organization's linked repositories, by name.
pub fn parse_linked(value: &Value) -> Vec<LinkedRepo> {
    let mut repos: Vec<LinkedRepo> = value
        .get("repositories")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|repo| {
                    // GitHub's id: `githubId` when the answer has it, else the tail of the row's id
                    // (`<installation>:<github id>`), as the Gateway's linked-repository rows are keyed.
                    let id = match repo.get("githubId") {
                        Some(Value::Number(number)) => number.to_string(),
                        Some(Value::String(text)) if !text.is_empty() => text.clone(),
                        _ => repo
                            .get("id")
                            .and_then(Value::as_str)
                            .and_then(|id| id.rsplit(':').next())
                            .filter(|tail| !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()))?
                            .to_string(),
                    };
                    Some(LinkedRepo {
                        key: format!("github:{id}"),
                        full_name: repo.get("fullName")?.as_str()?.to_string(),
                        private: repo.get("private").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    repos.sort_by_key(|repo| repo.full_name.to_lowercase());
    repos.dedup_by(|a, b| a.key == b.key);
    repos
}

/// The linked repository a remote's `host/owner/name` key names, if the organization linked it.
pub fn linked_for<'a>(linked: &'a [LinkedRepo], repo_key: &str) -> Option<&'a LinkedRepo> {
    let name = repo_key.strip_prefix("github.com/")?;
    linked.iter().find(|repo| repo.full_name.eq_ignore_ascii_case(name))
}

/// A person or a team, as a project member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Person,
    Team,
}

impl Subject {
    /// The path's `subjectKind`.
    pub fn path_kind(self) -> &'static str {
        match self {
            Subject::Person => "user",
            Subject::Team => "team",
        }
    }
}

/// Someone the dialog can add: a person of the organization or one of its teams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub subject: Subject,
    pub id: String,
    pub name: String,
    /// An email, or "2 people".
    pub detail: String,
    /// An owner or admin of the organization: admin of every project already, with no row needed.
    pub org_admin: bool,
}

/// `GET /v1/orgs/members`, by name.
pub fn parse_people(value: &Value) -> Vec<Candidate> {
    let text = |row: &Value, field: &str| row.get(field).and_then(Value::as_str).unwrap_or("").to_string();
    let mut people: Vec<Candidate> = value
        .get("members")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|row| {
                    let id = text(row, "userId");
                    if id.is_empty() {
                        return None;
                    }
                    let (name, email) = (text(row, "name"), text(row, "email"));
                    let shown = [&name, &email, &id].into_iter().find(|each| !each.is_empty())?.clone();
                    Some(Candidate {
                        subject: Subject::Person,
                        name: shown,
                        detail: email,
                        org_admin: matches!(text(row, "role").as_str(), "owner" | "admin"),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    people.sort_by_key(|person| person.name.to_lowercase());
    people
}

/// `GET /v1/teams`, by name.
pub fn parse_teams(value: &Value) -> Vec<Candidate> {
    let mut teams: Vec<Candidate> = value
        .get("teams")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|team| {
                    let id = team.get("id").and_then(Value::as_str)?.to_string();
                    let slug = team.get("slug").and_then(Value::as_str).unwrap_or(&id);
                    let count = ["members", "memberCount"]
                        .into_iter()
                        .find_map(|field| team.get(field).and_then(Value::as_u64));
                    Some(Candidate {
                        subject: Subject::Team,
                        name: team.get("name").and_then(Value::as_str).unwrap_or(slug).to_string(),
                        detail: match count {
                            Some(1) => "1 person".into(),
                            Some(count) => format!("{count} people"),
                            None => String::new(),
                        },
                        org_admin: false,
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    teams.sort_by_key(|team| team.name.to_lowercase());
    teams
}

/// A member's role in the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberRole {
    Member,
    Admin,
}

impl MemberRole {
    pub fn as_str(self) -> &'static str {
        match self {
            MemberRole::Member => "member",
            MemberRole::Admin => "admin",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MemberRole::Member => "Member",
            MemberRole::Admin => "Admin",
        }
    }
}

/// Someone added in the dialog, with their role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberPick {
    pub who: Candidate,
    pub role: MemberRole,
}

/// What the dialog sends.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub name: String,
    pub owner: Owner,
    pub repos: Vec<LinkedRepo>,
    pub members: Vec<MemberPick>,
}

/// One call of a create.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Create,
    Repo(LinkedRepo),
    Member(MemberPick),
}

/// The calls `draft` makes, in order: the project, its repositories, then its members. A personal project, and any
/// project of a personal organization, takes no members; nor does an organization's admin need a row.
pub fn steps(draft: &Draft, personal_org: bool) -> Vec<Step> {
    let mut steps = vec![Step::Create];
    steps.extend(draft.repos.iter().cloned().map(Step::Repo));
    if draft.owner == Owner::Company && !personal_org {
        steps.extend(
            draft
                .members
                .iter()
                .filter(|member| !member.who.org_admin)
                .cloned()
                .map(Step::Member),
        );
    }
    steps
}

/// `POST /v1/projects`'s body. A personal organization's project is its own: `ownerKind` is left out.
pub fn create_body(name: &str, owner: Owner, personal_org: bool) -> Value {
    if owner == Owner::Personal && !personal_org {
        json!({ "name": name.trim(), "ownerKind": "person" })
    } else {
        json!({ "name": name.trim() })
    }
}

/// The call a step makes: Create sends `create` (`create_body`); a later step needs the project's `id`.
pub fn step_call(step: &Step, id: Option<&str>, create: Option<Value>) -> Option<(Verb, String, Option<Value>)> {
    use nexus_client::projects;
    match (step, id) {
        (Step::Create, _) => Some((Verb::Post, projects::LIST.to_string(), create)),
        (_, None) => None,
        (Step::Repo(repo), Some(id)) => Some((Verb::Put, projects::repo(id, &repo.key), None)),
        (Step::Member(member), Some(id)) => Some((
            Verb::Put,
            projects::member(id, member.who.subject.path_kind(), &member.who.id),
            Some(json!({ "role": member.role.as_str() })),
        )),
    }
}

/// A fresh idempotency key for one step.
pub fn new_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn code_of(error: &nexus_client::Error) -> (u16, &str) {
    match error {
        nexus_client::Error::Core(core) => (core.status, core.code.as_deref().unwrap_or("")),
        _ => (0, ""),
    }
}

/// The Gateway's own words as a sentence, else "Try again.".
fn gateway_words(error: &nexus_client::Error) -> String {
    match error {
        nexus_client::Error::Core(core) if !core.message.trim().is_empty() => {
            let message = core.message.trim().trim_end_matches('.');
            let mut chars = message.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>() + ".")
                .unwrap_or_default()
        }
        _ => "Try again.".into(),
    }
}

/// The name field's refusal (409 `project_slug_taken`), if `error` is one.
pub fn name_taken(error: &nexus_client::Error, org: &str) -> Option<String> {
    (code_of(error) == (409, "project_slug_taken")).then(|| format!("That name is taken in {org}. Try another."))
}

/// Why the project was not made.
pub fn create_error(error: &nexus_client::Error, owner: Owner, org: &str) -> String {
    if let Some(taken) = name_taken(error, org) {
        return taken;
    }
    match code_of(error) {
        (409, "project_limit") if owner == Owner::Personal => {
            "You have as many personal projects as one person can have.".into()
        }
        (409, "project_limit") => {
            format!("{org} has as many projects as it can have. An admin archives one to make room.")
        }
        (403, _) => format!("You can't make projects in {org}."),
        _ if offline(error) => "Nexus couldn't reach the Gateway. Try again.".into(),
        _ => gateway_words(error),
    }
}

/// Why a step after Create did not save.
pub fn step_error(error: &nexus_client::Error, step: &Step, org: &str) -> String {
    let code = code_of(error);
    if offline(error) {
        return "Nexus couldn't reach the Gateway.".into();
    }
    match (step, code) {
        (Step::Repo(repo), (_, "repository_not_linked")) => format!(
            "{} isn't linked to {org} any more. An admin links it again in Settings › Repositories.",
            repo.full_name
        ),
        (Step::Repo(_), (_, "project_repo_limit")) => "The project has as many repositories as it can have.".into(),
        (Step::Member(member), (_, "unknown_member" | "unknown_team")) => {
            format!("{} isn't in {org} any more.", member.who.name)
        }
        (Step::Member(_), (_, "project_member_limit")) => "The project has as many members as it can have.".into(),
        (_, (403, _)) => "Only a project admin can change it.".into(),
        _ => gateway_words(error),
    }
}

/// What a step is, in the dialog's words.
pub fn step_label(step: &Step) -> String {
    match step {
        Step::Create => "the project".into(),
        Step::Repo(repo) => repo.full_name.clone(),
        Step::Member(member) => member.who.name.clone(),
    }
}

/// Whether the person's GitHub sign-in can read a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Readable,
    Unreadable,
    /// No sign-in to ask with, or a list too long to be sure.
    Unknown,
}

/// The most repositories `Cloud::repos` reads: a list this long may leave some out.
pub const SEEN_LIMIT: usize = 200;

/// `full_name`'s access, from the repositories the person's GitHub sign-in lists (`Cloud::repos`). None: no list.
pub fn access(full_name: &str, seen: Option<&[String]>) -> Access {
    let Some(seen) = seen else {
        return Access::Unknown;
    };
    if seen.iter().any(|name| name.eq_ignore_ascii_case(full_name)) {
        Access::Readable
    } else if seen.len() >= SEEN_LIMIT {
        Access::Unknown
    } else {
        Access::Unreadable
    }
}

/// The projects that already list `full_name`, by name.
pub fn listed_in<'a>(projects: &'a [ProjectSummary], full_name: &str) -> Vec<&'a str> {
    projects
        .iter()
        .filter(|project| {
            project
                .repos
                .iter()
                .any(|repo| repo.full_name.eq_ignore_ascii_case(full_name))
        })
        .map(|project| project.name.as_str())
        .collect()
}

#[cfg(test)]
#[path = "project_create_tests.rs"]
mod tests;
