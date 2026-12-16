//! Name checks catch common setup mistakes. They cannot constrain an arbitrary executable.
use std::path::{Path, PathBuf};

pub(super) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(super) fn literal(value: &str) -> bool {
    !value.contains(hidden)
        && !value.contains(['$', '\x60', ';', '|', '<', '>'])
        && !value.contains("&&")
        && !value.starts_with('~')
}

pub(super) fn environment(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    let prefixes = [
        "ELECTRON_",
        "GLIBC_",
        "LD_",
        "DYLD_",
        "NODE_",
        "PYTHON",
        "RUBY",
        "PERL",
        "BASH_",
        "GIT_",
        "JAVA_",
        "JDK_",
        "DOTNET_",
        "NEXUS_",
        "GCONV_",
        "LUA_",
        "SSL_",
        "OPENSSL_",
        "VIRTUAL_ENV",
        "GODEBUG",
        "RUSTC_",
        "CARGO_",
        "XDG_",
        "BUN_",
        "DENO_",
        "GEM_",
        "PHP_",
        "COMPLUS_",
    ];
    !key.is_empty()
        && !key.as_bytes()[0].is_ascii_digit()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !prefixes.iter().any(|prefix| key.starts_with(prefix))
        && !matches!(
            key.as_str(),
            "PATH"
                | "PATHEXT"
                | "HOME"
                | "USERPROFILE"
                | "SHELL"
                | "COMSPEC"
                | "SYSTEMROOT"
                | "WINDIR"
                | "ENV"
                | "IFS"
                | "CLASSPATH"
                | "_JAVA_OPTIONS"
                | "ZDOTDIR"
                | "RUSTFLAGS"
                | "RUSTUP_HOME"
                | "PHPRC"
                | "MONO_ENV_OPTIONS"
                | "ERL_FLAGS"
                | "TCL_LIBRARY"
                | "TCLLIBPATH"
                | "JULIA_LOAD_PATH"
        )
}

#[cfg(any(windows, test))]
fn device_component(component: &str) -> bool {
    let stem = component
        .split(['.', ':'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn command(path: &Path) -> Result<(), &'static str> {
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return Err("Use an absolute command on a local drive.");
    }
    #[cfg(windows)]
    for part in path.components() {
        if let std::path::Component::Normal(name) = part {
            let name = name.to_string_lossy();
            if device_component(&name) || name.ends_with([' ', '.']) || name.contains(':') {
                return Err("Use a local command without Windows device names or alternate streams.");
            }
        }
    }
    let raw = path.to_str().ok_or("Use a UTF-8 command path.")?;
    if !path.is_absolute()
        || raw.starts_with("//")
        || raw.starts_with(r"\\")
        || !literal(raw)
        || path.components().any(|part| part == std::path::Component::ParentDir)
    {
        return Err("Use a local absolute command path without expansion.");
    }
    check_program(path)
}

fn check_program(path: &Path) -> Result<(), &'static str> {
    let file = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Missing command filename.")?
        .to_ascii_lowercase();
    if file.starts_with("ld-linux")
        || file.starts_with("ld-musl")
        || file.starts_with("ld64.so")
        || file.starts_with("ld.so")
        || file == "dyld"
    {
        return Err("Select the installed agent command directly.");
    }
    let name = file.strip_suffix(".exe").unwrap_or(&file);
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    // Check both the requested name and the symlink target. A renamed program can still run arbitrary code.
    let launchers = "apt apt-get ash awk bash bash-static brew bun bunx busybox busybox-static cargo choco cmd \
        cmdproxy conda corepack cscript csh dash deno dnf doas docker dotnet elixir env escript expect \
        fish flatpak gawk gem gjs go guile java js julia ksh lua mise mshta nice nix nix-shell node \
        nodejs nohup npm npx nu open osascript perl php pip pip-run pipenv pipx pkexec pnpm pnpx \
        poetry powershell pwsh py pypy python python3-config pythonw rscript ruby runuser rustc rustup \
        scoop setsid sh snap su sudo tclsh tcsh timeout ts-node tsx uv uvx volta winget wscript wsl \
        xargs yarn yarnpkg yum zsh";
    if launchers.split_ascii_whitespace().any(|launcher| launcher == base)
        || [".cmd", ".bat", ".ps1", ".sh", ".py", ".js", ".mjs", ".vbs"]
            .iter()
            .any(|suffix| file.ends_with(suffix))
    {
        return Err("Select the installed agent command directly.");
    }
    Ok(())
}

pub(super) fn resolve(path: &Path) -> Result<PathBuf, &'static str> {
    let error = "Cannot resolve command.";
    // Reject existing junctions before descending. This cannot prevent concurrent replacement
    // or detect mapped network drives. Windows launch still needs a local volume check.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let mut prefix = PathBuf::new();
        for part in path.components() {
            prefix.push(part);
            if matches!(part, std::path::Component::Normal(_))
                && prefix.symlink_metadata().map_err(|_| error)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return Err("Choose a command without Windows reparse points.");
            }
        }
    }
    path.canonicalize().map_err(|_| error)
}

// Android's access check uses real credentials. Only use it if they match effective credentials.
#[cfg(any(target_os = "android", all(unix, test)))]
fn same_credentials(
    real: (nix::unistd::Uid, nix::unistd::Gid),
    effective: (nix::unistd::Uid, nix::unistd::Gid),
) -> bool {
    real == effective
}

#[cfg(all(unix, test))]
#[test]
fn android_access_requires_matching_credentials() {
    use nix::unistd::{Gid, Uid};
    let real = (Uid::from_raw(1000), Gid::from_raw(1000));
    assert!(same_credentials(real, real));
    assert!(!same_credentials(real, (Uid::from_raw(1001), real.1)));
    assert!(!same_credentials(real, (real.0, Gid::from_raw(1001))));
}

pub(super) fn executable(resolved: &Path) -> Result<(), &'static str> {
    let error = "Select an existing executable command.";
    #[cfg(windows)]
    if !matches!(resolved.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::VerbatimDisk(_) | std::path::Prefix::Disk(_)))
        || !resolved.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(error);
    }
    check_program(resolved)?;
    let metadata = resolved.metadata().map_err(|_| error)?;
    if !metadata.is_file() {
        return Err(error);
    }
    #[cfg(unix)]
    {
        use nix::fcntl::{AT_FDCWD, AtFlags};
        use nix::unistd::{AccessFlags, faccessat};
        #[cfg(not(target_os = "android"))]
        let flags = AtFlags::AT_EACCESS;
        #[cfg(target_os = "android")]
        let flags = {
            use nix::unistd::{Gid, Uid};
            if !same_credentials((Uid::current(), Gid::current()), (Uid::effective(), Gid::effective())) {
                return Err(error);
            }
            AtFlags::empty()
        };
        faccessat(AT_FDCWD, resolved, AccessFlags::X_OK, flags).map_err(|_| error)?;
    }
    Ok(())
}

#[test]
fn rejects_windows_device_stems_before_extensions() {
    for name in [
        "NUL.exe",
        "nul .EXE",
        "PrN...",
        "AUX",
        "con.txt",
        "Com1.exe",
        "LPT².bin",
        "NUL:stream",
    ] {
        assert!(device_component(name));
    }
    for name in ["null.exe", "console.exe", "company.exe", "lpt10"] {
        assert!(!device_component(name));
    }
}
