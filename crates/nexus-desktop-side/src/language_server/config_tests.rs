use super::*;

#[test]
fn routes_supported_extensions_to_their_protocol_language_ids() {
    use ServerKind::*;

    for (file, kind, id) in [
        ("index.mjs", TypeScript, "javascript"),
        ("index.cjs", TypeScript, "javascript"),
        ("view.jsx", TypeScript, "javascriptreact"),
        ("module.mts", TypeScript, "typescript"),
        ("module.cts", TypeScript, "typescript"),
        ("view.tsx", TypeScript, "typescriptreact"),
        ("typing.pyi", Python, "python"),
        ("Main.java", Java, "java"),
        ("main.go", Go, "go"),
        ("Program.CS", CSharp, "csharp"),
        ("legacy.C", Clangd, "cpp"),
        ("main.rs", Rust, "rust"),
    ] {
        assert_eq!(language(Path::new(file)), Some((kind, id)), "{file}");
    }
    assert_eq!(language(Path::new("package.json")), None);
}

#[test]
fn prefers_workspace_markers_and_stops_at_the_session_folder() {
    use ServerKind::*;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let package = root.join("package");
    let src = package.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let file = src.join("code");

    for marker in [
        "package.json",
        "go.mod",
        "Example.csproj",
        "build.gradle.kts",
        "pyproject.toml",
    ] {
        std::fs::write(package.join(marker), "").unwrap();
    }
    for marker in ["go.work", "Example.slnx", "settings.gradle.kts", "Cargo.toml"] {
        std::fs::write(root.join(marker), "").unwrap();
    }
    for kind in [TypeScript, Python] {
        assert_eq!(project(kind, root, &file), Some(package.clone()));
    }
    for kind in [Go, CSharp, Java] {
        assert_eq!(project(kind, root, &file), Some(root.to_path_buf()));
        assert_eq!(project(kind, &package, &file), Some(package.clone()));
    }
    assert_eq!(project(Rust, &package, &file), None);
    assert_eq!(project(CSharp, &src, &file), None);
    assert_eq!(project(Python, &src, &file), Some(src));
}
