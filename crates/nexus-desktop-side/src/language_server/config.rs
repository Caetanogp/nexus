//! Language IDs and project boundaries for the installed servers.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ServerKind {
    Rust,
    Clangd,
    TypeScript,
    Python,
    Java,
    Go,
    CSharp,
}

impl ServerKind {
    pub(super) fn program(self) -> &'static str {
        match self {
            Self::Rust => "rust-analyzer",
            Self::Clangd => "clangd",
            Self::TypeScript => "typescript-language-server",
            Self::Python => "pylsp",
            Self::Java => "jdtls",
            Self::Go => "gopls",
            Self::CSharp => "csharp-ls",
        }
    }

    pub(super) fn args(self) -> &'static [&'static str] {
        match self {
            Self::TypeScript => &["--stdio"],
            Self::Go => &["serve"],
            _ => &[],
        }
    }
}

pub(super) fn language(path: &Path) -> Option<(ServerKind, &'static str)> {
    use ServerKind::*;

    let ext = path.extension()?.to_str()?;
    if ext == "C" || ext == "H" {
        return Some((Clangd, "cpp"));
    }
    match ext.to_ascii_lowercase().as_str() {
        "rs" => Some((Rust, "rust")),
        "c" | "h" => Some((Clangd, "c")),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Some((Clangd, "cpp")),
        "js" | "mjs" | "cjs" => Some((TypeScript, "javascript")),
        "jsx" => Some((TypeScript, "javascriptreact")),
        "ts" | "mts" | "cts" => Some((TypeScript, "typescript")),
        "tsx" => Some((TypeScript, "typescriptreact")),
        "py" | "pyi" | "pyw" => Some((Python, "python")),
        "java" => Some((Java, "java")),
        "go" => Some((Go, "go")),
        "cs" => Some((CSharp, "csharp")),
        _ => None,
    }
}

pub(super) fn project(kind: ServerKind, scope: &Path, file: &Path) -> Option<PathBuf> {
    use ServerKind::*;

    let directories = || {
        file.parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .take_while(|dir| dir.starts_with(scope))
    };
    let nearest = |markers: &[&str]| directories().find(|dir| markers.iter().any(|name| dir.join(name).is_file()));

    let root = match kind {
        Rust => nearest(&["Cargo.toml", "rust-project.json"]),
        Clangd => nearest(&["compile_commands.json", "compile_flags.txt", ".clangd"]),
        TypeScript => nearest(&["tsconfig.json", "jsconfig.json", "package.json"]),
        Python => nearest(&["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "Pipfile"]),
        Java => nearest(&["settings.gradle", "settings.gradle.kts"])
            .or_else(|| nearest(&["pom.xml", "build.gradle", "build.gradle.kts", ".project"])),
        Go => nearest(&["go.work"]).or_else(|| nearest(&["go.mod"])),
        CSharp => directories()
            .find(|dir| contains_project_file(dir, &["sln", "slnx"]))
            .or_else(|| directories().find(|dir| contains_project_file(dir, &["csproj"]))),
    };
    root.or_else(|| (!matches!(kind, Rust | CSharp)).then_some(scope))
        .map(Path::to_path_buf)
}

fn contains_project_file(directory: &Path, extensions: &[&str]) -> bool {
    std::fs::read_dir(directory).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| extensions.iter().any(|expected| ext.eq_ignore_ascii_case(expected)))
                && path.is_file()
        })
    })
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
