use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nexus-disk-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("parent dir");
    std::fs::write(path, vec![7u8; bytes]).expect("file");
}

#[test]
fn a_worktree_splits_into_build_output_dependencies_and_source() {
    let dir = scratch("split");
    write(&dir.join("src/main.rs"), 64 * 1024);
    write(&dir.join("target/debug/app"), 512 * 1024);
    write(&dir.join("web/node_modules/pkg/index.js"), 128 * 1024);
    write(&dir.join("web/dist/app.js"), 32 * 1024);
    let size = worktree_size(&dir);
    assert!(size.build >= (512 + 32) * 1024, "{size:?}");
    assert!(size.dependencies >= 128 * 1024, "{size:?}");
    assert!(size.source >= 64 * 1024 && size.source < 256 * 1024, "{size:?}");
    let names: Vec<&str> = size.output.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["target", "web/node_modules", "web/dist"]);
    assert_eq!(size.total(), size.build + size.dependencies + size.source);
    assert_eq!(size.output_total(), size.build + size.dependencies);
    let mut found = output_dirs(&dir);
    found.sort();
    assert_eq!(
        found,
        [dir.join("target"), dir.join("web/dist"), dir.join("web/node_modules")]
    );
    assert!(output_changed(&dir).is_some());
    assert_eq!(
        output_changed_in(&dir, &size),
        output_changed(&dir),
        "the folders the walk found tell the same time"
    );
    assert!(dir_size(&dir) >= size.total() - 64 * 1024);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_with_no_output_has_none_and_a_missing_one_is_empty() {
    let dir = scratch("plain");
    write(&dir.join("README.md"), 10);
    assert!(output_dirs(&dir).is_empty());
    assert_eq!(output_changed(&dir), None);
    assert_eq!(output_changed_in(&dir, &worktree_size(&dir)), None);
    assert_eq!(worktree_size(&dir.join("gone")), WorktreeSize::default());
    assert_eq!(dir_size(&dir.join("gone")), 0);
    if cfg!(unix) {
        assert!(free_bytes(&dir).is_some_and(|free| free > 0));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_hard_link_counts_once_and_a_symlink_is_not_followed() {
    let dir = scratch("links");
    write(&dir.join("a.bin"), 256 * 1024);
    std::fs::hard_link(dir.join("a.bin"), dir.join("b.bin")).expect("hard link");
    std::os::unix::fs::symlink("/usr", dir.join("usr")).expect("symlink");
    let size = dir_size(&dir);
    assert!((256 * 1024..2 * 256 * 1024).contains(&size), "{size}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cache_measures_again_only_when_stale() {
    let mut cache = SizeCache::new(Duration::from_secs(60));
    let path = PathBuf::from("/w/a");
    let now = Instant::now();
    assert!(cache.stale(&path, now));
    cache.put(path.clone(), now, 42u64);
    assert_eq!(cache.get(&path), Some(42));
    assert!(!cache.stale(&path, now + Duration::from_secs(30)));
    assert!(cache.stale(&path, now + Duration::from_secs(61)));
    cache.forget(&path);
    assert_eq!(cache.get(&path), None);
}
