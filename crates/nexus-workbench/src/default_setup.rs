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

#[cfg(test)]
mod tests {
    #[test]
    fn the_default_is_a_bash_script_that_never_fails() {
        assert!(super::SCRIPT.starts_with("#!/usr/bin/env bash\n"));
        assert!(super::SCRIPT.trim_end().ends_with("exit 0"));
    }
}
