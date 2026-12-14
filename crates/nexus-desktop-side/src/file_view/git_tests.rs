use std::path::Path;

use super::affects_head;

#[test]
fn watch_matches_commit_metadata_including_nested_refs() {
    let dir = Path::new(".git");
    for path in [
        ".git",
        ".git/HEAD",
        ".git/index",
        ".git/packed-refs",
        ".git/refs/heads/topic/foo",
        ".git/reftable/tables.list",
    ] {
        assert!(affects_head(Path::new(path), dir), "{path}");
    }
    for path in [".git/HEAD.lock", ".git/objects/aa/one", ".git/logs/HEAD", "src/lib.rs"] {
        assert!(!affects_head(Path::new(path), dir), "{path}");
    }
}
