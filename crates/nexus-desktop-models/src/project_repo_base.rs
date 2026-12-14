//! A project repository's base branch: the branch a cloud machine clones it at. The project page sets or clears it
//! with `PUT /v1/projects/{id}/repos/{repoKey}` and a body (`{"baseBranch": "<name>"}`, or `null` for the default
//! branch). A Gateway whose project answer does not say the base yet shows what this page saved, until it does.

use std::collections::HashMap;

use gpui_kit::Context;
use serde_json::{Value, json};

use super::project_create::new_key;
use super::project_part_writes::{SecretSave, refusal};
use super::project_store::RepoRef;
use super::projects_mode::ProjectsMode;
use nexus_desktop_services::gateway_call::Verb;

/// The PUT's body: the base to set, or `null` to go back to the default branch.
pub fn base_body(branch: Option<&str>) -> Value {
    json!({ "baseBranch": branch })
}

/// A typed base, trimmed: None for an empty field (the default branch); Err for a name git would refuse.
pub fn typed_base(text: &str) -> Result<Option<String>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if nexus_workbench::clone::branch_name(text) {
        Ok(Some(text.to_string()))
    } else {
        Err("That isn't a branch name git takes.")
    }
}

/// The base a repository shows: what this page saved, else what the project's answer says.
pub fn shown_base(repo: &RepoRef, saved: &HashMap<String, Option<String>>) -> Option<String> {
    match repo.repo_key.as_ref().and_then(|key| saved.get(key)) {
        Some(saved) => saved.clone(),
        None => repo.base_branch.clone(),
    }
}

/// Why the base did not save.
fn base_error(error: &nexus_client::Error, repo: &str, project: &str) -> (String, bool) {
    if let nexus_client::Error::Core(core) = error
        && core.status == 400
        && core.code.as_deref() == Some("base_branch_invalid")
    {
        return (
            format!("{repo}'s base wasn't saved. That isn't a branch name git takes."),
            false,
        );
    }
    let (line, refused) = refusal(error, project);
    (format!("{repo}'s base wasn't saved. {line}"), refused)
}

impl ProjectsMode {
    /// Set (`Some`) or clear (`None`) `repo`'s base branch in project `id`. Nothing shows until the Gateway answers.
    pub fn set_repo_base(
        &mut self,
        id: &str,
        project: &str,
        repo: &RepoRef,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = repo.repo_key.clone() else {
            return;
        };
        if self.page_mut(id).writes.base_save == SecretSave::Saving {
            return;
        }
        let path = nexus_client::projects::repo(id, &key);
        let body = Some(base_body(branch.as_deref()));
        let (project_id, project, name) = (id.to_string(), project.to_string(), repo.full_name.clone());
        let task = self.send(Verb::Put, path, body, new_key(), cx, move |this, answer, _| {
            let writes = &mut this.page_mut(&project_id).writes;
            writes.base_task = None;
            match answer {
                Ok(_) => {
                    writes.bases.insert(key, branch);
                    writes.base_save = SecretSave::Saved;
                }
                Err(error) => {
                    let (line, refused) = base_error(&error, &name, &project);
                    writes.demoted |= refused;
                    writes.base_save = SecretSave::Failed(line);
                }
            }
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.base_save = SecretSave::Saving;
            writes.base_task = Some(task);
            cx.notify();
        }
    }

    /// The base dialog closed: its save state goes.
    pub fn clear_base_save(&mut self, id: &str) {
        let writes = &mut self.page_mut(id).writes;
        if writes.base_save != SecretSave::Saving {
            writes.base_save = SecretSave::Idle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(base: Option<&str>) -> RepoRef {
        RepoRef {
            key: "github.com/acme/web".into(),
            full_name: "acme/web".into(),
            repo_key: Some("github:1".into()),
            base_branch: base.map(String::from),
        }
    }

    #[test]
    fn the_body_sets_or_clears_the_base() {
        assert_eq!(base_body(Some("develop")), json!({ "baseBranch": "develop" }));
        assert_eq!(base_body(None), json!({ "baseBranch": null }));
    }

    #[test]
    fn a_typed_base_is_trimmed_empty_is_the_default_and_a_bad_name_is_refused() {
        assert_eq!(typed_base("  release/1.2 "), Ok(Some("release/1.2".into())));
        assert_eq!(typed_base("   "), Ok(None));
        assert!(typed_base("-x").is_err());
        assert!(typed_base("a b").is_err());
    }

    /// The link states: linked with no base, linked with a base, and a base saved here (set or cleared) over the
    /// project's answer.
    #[test]
    fn a_saved_base_shows_over_the_answer_until_it_says_the_same() {
        let mut saved = HashMap::new();
        assert_eq!(shown_base(&repo(None), &saved), None);
        assert_eq!(shown_base(&repo(Some("main")), &saved).as_deref(), Some("main"));
        saved.insert("github:1".to_string(), Some("develop".to_string()));
        assert_eq!(shown_base(&repo(None), &saved).as_deref(), Some("develop"));
        saved.insert("github:1".to_string(), None);
        assert_eq!(shown_base(&repo(Some("main")), &saved), None);
    }

    #[test]
    fn a_refused_name_says_so() {
        let error = nexus_client::Error::Core(Box::new(nexus_client::CoreError {
            status: 400,
            code: Some("base_branch_invalid".into()),
            message: "bad".into(),
            interval: None,
            details: None,
        }));
        let (line, refused) = base_error(&error, "acme/web", "Web");
        assert_eq!(
            line,
            "acme/web's base wasn't saved. That isn't a branch name git takes."
        );
        assert!(!refused);
    }
}
