//! The Nexus default setup script: what a project's setup runs while the project has no script of its own. It runs
//! in the project's folder, which holds every repository side by side, and installs each one's dependencies from its
//! lockfile. A missing tool or a failed install never fails it: it always exits 0.
//!
//! The Setup tab shows this text as it is, and "Write your own" starts the editor from it, so the two never differ.

/// The script, as the Setup tab shows it and the machine runs it.
pub const SCRIPT: &str = r#"#!/usr/bin/env bash
# Nexus default: runs while this project has no setup script.
# Installs each repo's dependencies from its lockfile. Never fails.
for repo in */; do
  cd "$repo" || continue
  [ -f package-lock.json ] && npm ci
  [ -f pnpm-lock.yaml ]    && pnpm install --frozen-lockfile
  [ -f yarn.lock ]         && yarn install --frozen-lockfile
  [ -f uv.lock ]           && uv sync
  [ -f Cargo.toml ]        && cargo fetch
  [ -f go.mod ]            && go mod download
  cd ..
done; exit 0
"#;

/// The variable a setup script on this computer reads for the project's folder (in a worktree: the repository the
/// worktree came from).
pub const PROJECT_ROOT: &str = "NEXUS_PROJECT_ROOT";

/// Which setup a local project runs. A Gateway project's own copy here runs it once in its folder, after its repos are
/// cloned and on Run again (`crate::folder_setup`); a plain local project runs it in each new worktree
/// (`crate::setup`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalSetup {
    /// The script saved for the project.
    Saved(String),
    /// [`SCRIPT`], as in the cloud: the folder is a Gateway project's own copy and has no script saved.
    Default,
    /// Nothing: a plain local project with no script saved.
    None,
}

impl LocalSetup {
    /// The setup for a project with `saved` (blank counts as none) whose folder is a Gateway project's own copy
    /// (`linked`). The default is never saved: "Use the Nexus default" is the same as clearing the script.
    pub fn of(saved: Option<String>, linked: bool) -> Self {
        match saved.filter(|script| !script.trim().is_empty()) {
            Some(script) => LocalSetup::Saved(script),
            None if linked => LocalSetup::Default,
            None => LocalSetup::None,
        }
    }

    /// The script that runs, if any.
    pub fn script(&self) -> Option<&str> {
        match self {
            LocalSetup::Saved(script) => Some(script),
            LocalSetup::Default => Some(SCRIPT),
            LocalSetup::None => None,
        }
    }

    pub fn is_default(&self) -> bool {
        matches!(self, LocalSetup::Default)
    }
}

#[cfg(test)]
mod tests {
    use super::{LocalSetup, SCRIPT};

    #[test]
    fn the_default_never_fails_and_runs_in_plain_sh() {
        assert!(SCRIPT.starts_with("#!/usr/bin/env bash\n"));
        assert!(SCRIPT.trim_end().ends_with("exit 0"));
        // This computer runs it with `/bin/sh -c`, where the first line is only a comment.
        assert!(!SCRIPT.contains("[["), "plain sh, no bash tests");
    }

    #[test]
    fn a_linked_folder_with_no_script_runs_the_cloud_default() {
        assert_eq!(LocalSetup::of(None, true), LocalSetup::Default);
        assert_eq!(LocalSetup::of(Some("  \n".into()), true), LocalSetup::Default);
        assert_eq!(LocalSetup::of(None, true).script(), Some(SCRIPT));
    }

    #[test]
    fn a_plain_folder_with_no_script_runs_nothing() {
        assert_eq!(LocalSetup::of(None, false), LocalSetup::None);
        assert_eq!(LocalSetup::of(None, false).script(), None);
    }

    #[test]
    fn a_saved_script_runs_whether_linked_or_not() {
        for linked in [true, false] {
            let setup = LocalSetup::of(Some("npm ci".into()), linked);
            assert_eq!(setup, LocalSetup::Saved("npm ci".into()));
            assert_eq!(setup.script(), Some("npm ci"));
            assert!(!setup.is_default());
        }
    }
}
