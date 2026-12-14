use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Resolves a temporary directory using the environment and working directory passed to the child.
#[cfg(unix)]
pub(crate) fn child_temp_dir(env: &HashMap<String, String>, cwd: &Path) -> PathBuf {
    env.get("TMPDIR")
        .filter(|path| !path.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), |path| cwd.join(path))
}

#[cfg(not(unix))]
pub(crate) fn child_temp_dir(_env: &HashMap<String, String>, _cwd: &Path) -> PathBuf {
    std::env::temp_dir()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_childs_absolute_relative_empty_and_absent_tmpdir() {
        let cwd = Path::new("/work");
        for (tmpdir, expected) in [
            (Some("/scratch"), "/scratch"),
            (Some("scratch"), "/work/scratch"),
            (Some(""), "/tmp"),
            (None, "/tmp"),
        ] {
            let env = tmpdir
                .map(|path| ("TMPDIR".to_owned(), path.to_owned()))
                .into_iter()
                .collect();
            assert_eq!(child_temp_dir(&env, cwd), Path::new(expected));
        }
    }
}
