//! Gateway's project routes. Each path is named once here. The caller sends the call with its own transport.

use crate::url::enc;

/// `GET`: the organization's projects. A Gateway that keeps projects off, or is older, answers 404. `POST`
/// (`{"name": ..., "ownerKind"?: "person"}`): make a project.
pub const LIST: &str = "/v1/projects";

/// `GET`: the repositories the organization linked with the Nexus GitHub App. New project picks from them.
pub const LINKED_REPOS: &str = "/v1/github/repositories";

/// `GET`: the organization's people. New project adds members from them.
pub const ORG_MEMBERS: &str = "/v1/orgs/members";

/// `GET`: the organization's teams. New project adds members from them.
pub const TEAMS: &str = "/v1/teams";

/// `GET` or `PATCH` (`{"name": ...}`): one project, by its id.
pub fn one(id: &str) -> String {
    format!("{LIST}/{}", enc(id))
}

/// `PUT`: add repository `key` (`github:<id>`) to project `id`.
pub fn repo(id: &str, key: &str) -> String {
    format!("{}/repos/{}", one(id), enc(key))
}

/// `PUT` (`{"role": ...}`): add a member to project `id`, or change their role. `DELETE`: remove them. `kind` is the
/// subject's kind (`user` or `team`).
pub fn member(id: &str, kind: &str, member: &str) -> String {
    format!("{}/members/{kind}/{}", one(id), enc(member))
}

/// `GET`: project `id`'s instructions for every agent in it (`{"text", "sha256", "version", "updatedAt"}`). `PUT`
/// (`{"text": ...}`): a project admin replaces them; empty clears them. A Gateway with the feature off answers 404.
pub fn instructions(id: &str) -> String {
    format!("{}/instructions", one(id))
}

/// `GET`: project `id`'s member rows (`{"data": [{subjectKind, subjectId, role, ...}]}`).
pub fn members(id: &str) -> String {
    format!("{}/members", one(id))
}

/// `GET`: project `id`'s secrets, names only (`{"data": [{name, updatedBy, updatedAt}]}`). No route returns a value.
pub fn secrets(id: &str) -> String {
    format!("{}/secrets", one(id))
}

/// `PUT` (`{"value": ...}`): set secret `name` of project `id`. `DELETE`: remove it.
pub fn secret(id: &str, name: &str) -> String {
    format!("{}/secrets/{}", one(id), enc(name))
}

/// `GET`: the organization's shared secrets, names only. Sessions of every project get them.
pub const ORG_SECRETS: &str = "/v1/secrets/org";

/// `GET`: project `id`'s setup: its current version, script and check status (`unknown`, `verifying`, `ok`,
/// `failed`).
pub fn setup(id: &str) -> String {
    format!("{}/setup", one(id))
}

/// `GET`: project `id`'s setup versions, newest first. `POST` (`{"script": ...}`): save a new version, which starts a
/// check.
pub fn setup_versions(id: &str) -> String {
    format!("{}/setup/versions", one(id))
}

/// `POST`: check project `id`'s current setup again on a clean cloud machine.
pub fn setup_check(id: &str) -> String {
    format!("{}/setup/check", one(id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_project_s_path_encodes_its_id() {
        assert_eq!(super::one("web"), "/v1/projects/web");
        assert_eq!(super::one("a/b c"), "/v1/projects/a%2Fb%20c");
    }

    #[test]
    fn a_repo_and_a_member_path_encode_each_part() {
        assert_eq!(super::repo("p 1", "github:1"), "/v1/projects/p%201/repos/github%3A1");
        assert_eq!(
            super::member("p1", "user", "carol"),
            "/v1/projects/p1/members/user/carol"
        );
    }

    #[test]
    fn the_project_page_s_paths_hang_off_the_project() {
        assert_eq!(super::members("p 1"), "/v1/projects/p%201/members");
        assert_eq!(super::secrets("p1"), "/v1/projects/p1/secrets");
        assert_eq!(super::secret("p1", "A/B"), "/v1/projects/p1/secrets/A%2FB");
        assert_eq!(super::setup("p1"), "/v1/projects/p1/setup");
        assert_eq!(super::setup_versions("p1"), "/v1/projects/p1/setup/versions");
        assert_eq!(super::setup_check("p1"), "/v1/projects/p1/setup/check");
    }
}
