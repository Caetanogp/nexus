// `cef_dirs`: the folder under `CEF_PATH` that holds `libcef`, and the folder of its resources. Included by the app's
// build script (rpath) and the `nexus-desktop-web` crate's (`NEXUS_CEF_RESOURCES`). Uses `Path` and `PathBuf`, which
// the including script brings into scope. None on macOS, where CEF is a framework the app loads from its bundle, and
// with no `CEF_PATH`.

/// `cef-dll-sys` downloads CEF's binary distribution under `CEF_PATH` (`.cargo/config.toml`).
fn cef_dirs() -> Option<(PathBuf, PathBuf)> {
    println!("cargo::rerun-if-env-changed=CEF_PATH");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        return None;
    }
    let root = std::env::var_os("CEF_PATH").map(PathBuf::from)?;
    let library = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        "libcef.dll"
    } else {
        "libcef.so"
    };
    let Some(dir) = find(&root, library, 4) else {
        println!(
            "cargo::warning=no {library} under {}; web views will not start",
            root.display()
        );
        return None;
    };
    // `libcef.so` sits in `Release/`, its resources (`*.pak`, `icudtl.dat`, `locales/`) beside it or in
    // `Resources/`, depending on the distribution.
    let resources = [dir.join("../Resources"), dir.clone()]
        .into_iter()
        .find(|path| path.join("resources.pak").exists() || path.join("icudtl.dat").exists())
        .unwrap_or_else(|| dir.clone());
    let resources = resources.canonicalize().unwrap_or(resources);
    println!("cargo::rerun-if-changed={}", dir.display());
    Some((dir, resources))
}

/// The first folder under `root`, `depth` levels down at most, that holds `file`.
fn find(root: &Path, file: &str, depth: usize) -> Option<PathBuf> {
    if root.join(file).exists() {
        return root.canonicalize().ok();
    }
    if depth == 0 {
        return None;
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    entries.into_iter().find_map(|path| find(&path, file, depth - 1))
}
