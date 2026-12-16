use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use nexus_agents::Agent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallMethod {
    Homebrew(BrewKind),
    Nix,
    Volta,
    Bun,
    Pnpm,
    Npm { prefix: PathBuf },
    Cargo,
    Mise,
    WinGet,
    ClaudeInstaller,
    CodexInstaller { root: PathBuf },
    GrokInstaller,
    AntigravityInstaller,
    OpencodeInstaller,
    SystemPackage(SystemPackage),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    pub method: InstallMethod,
    pub(crate) launcher: PathBuf,
    pub(crate) binary: PathBuf,
    pub(crate) context: InstallContext,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstallContext {
    home: Option<PathBuf>,
    codex_home: Option<PathBuf>,
    brew_prefix: Option<PathBuf>,
    pub(crate) path: Vec<PathBuf>,
}

impl InstallContext {
    pub(crate) fn from_env(env: &dyn Fn(&str) -> Option<String>, path: Vec<PathBuf>) -> Self {
        Self {
            home: env("HOME").or_else(|| env("USERPROFILE")).map(PathBuf::from),
            codex_home: env("CODEX_HOME").map(PathBuf::from),
            brew_prefix: env("HOMEBREW_PREFIX").map(PathBuf::from),
            path,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrewKind {
    Formula,
    Cask,
}

impl Installation {
    pub(crate) fn detect(agent: Agent, bin: &Path, context: InstallContext) -> Self {
        let launcher = std::path::absolute(bin).unwrap_or_else(|_| bin.to_path_buf());
        let Ok(binary) = launcher.canonicalize() else {
            return Self {
                method: InstallMethod::Unknown,
                binary: launcher.clone(),
                launcher,
                context,
            };
        };
        let canonical = |path: &PathBuf| path.canonicalize().unwrap_or_else(|_| path.clone());
        let locations = InstallContext {
            home: context.home.as_ref().map(canonical),
            codex_home: context.codex_home.as_ref().map(canonical),
            brew_prefix: context.brew_prefix.as_ref().map(canonical),
            path: Vec::new(),
        };
        let resolved_launcher = launcher
            .parent()
            .and_then(|dir| dir.canonicalize().ok())
            .zip(launcher.file_name())
            .map_or_else(|| launcher.clone(), |(dir, file)| dir.join(file));
        let method = classify(
            agent,
            &resolved_launcher,
            &binary,
            &locations,
            cfg!(target_os = "linux"),
            system_owner,
        );
        #[cfg(windows)]
        let method = if method == InstallMethod::Unknown {
            windows_npm_target(&launcher).map_or(method, |(prefix, _)| InstallMethod::Npm { prefix })
        } else {
            method
        };
        Self {
            method,
            launcher,
            binary,
            context,
        }
    }

    pub(crate) fn writable(&self) -> bool {
        self.method.can_update(&self.launcher, &self.binary)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemPackage {
    pub manager: PackageManager,
    pub package: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum Ownership {
    Owned(SystemPackage),
    NotOwned,
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacmanSource {
    Repository,
    Foreign,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Pacman(PacmanSource),
    Apt,
    Dnf,
    Apk,
}

impl PackageManager {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pacman(_) => "pacman",
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Apk => "apk",
        }
    }
}

impl InstallMethod {
    pub(crate) fn can_update(&self, launcher: &Path, binary: &Path) -> bool {
        let parents_writable = || writable_parent(launcher) && writable_parent(binary);
        match self {
            Self::Npm { prefix } => {
                let modules = if cfg!(windows) {
                    "node_modules"
                } else {
                    "lib/node_modules"
                };
                let modules = prefix.join(modules);
                #[cfg(windows)]
                let target = windows_npm_target(launcher).map(|(_, target)| target);
                #[cfg(windows)]
                let binary = target.as_deref().unwrap_or(binary);
                let scope = modules
                    .canonicalize()
                    .ok()
                    .and_then(|dir| binary.strip_prefix(dir).ok())
                    .and_then(|path| path.iter().next())
                    .filter(|part| part.to_string_lossy().starts_with('@'));
                writable_directory(prefix)
                    && writable_directory(&modules)
                    && (cfg!(windows) || writable_directory(&prefix.join("bin")))
                    && writable_parent(launcher)
                    && writable_parent(binary)
                    && scope.is_none_or(|scope| writable_directory(&modules.join(scope)))
            }
            Self::CodexInstaller { root } => {
                launcher != binary
                    && launcher.file_name() == Some(OsStr::new("codex"))
                    && parents_writable()
                    && writable_directory(root)
                    && writable_directory(&root.join("releases"))
            }
            Self::ClaudeInstaller | Self::GrokInstaller | Self::AntigravityInstaller | Self::OpencodeInstaller => {
                parents_writable()
            }
            Self::Homebrew(_)
            | Self::Nix
            | Self::Volta
            | Self::Bun
            | Self::Pnpm
            | Self::Cargo
            | Self::Mise
            | Self::WinGet
            | Self::SystemPackage(_)
            | Self::Unknown => false,
        }
    }

    pub fn description(&self) -> String {
        let manager = match self {
            Self::Homebrew(_) => "Homebrew",
            Self::Nix => "Nix",
            Self::Volta => "Volta",
            Self::Bun => "Bun",
            Self::Pnpm => "pnpm",
            Self::Cargo => "Cargo",
            Self::Mise => "mise",
            Self::WinGet => "WinGet",
            Self::ClaudeInstaller => "the Claude Code installer",
            Self::CodexInstaller { .. } => "the Codex installer",
            Self::GrokInstaller => "the Grok installer",
            Self::AntigravityInstaller => "the Antigravity installer",
            Self::OpencodeInstaller => "the OpenCode installer",
            Self::Npm { prefix } => return format!("Installed with npm in {}.", prefix.display()),
            Self::SystemPackage(owner) => {
                let version = owner.version.as_deref().map_or(String::new(), |v| format!(" {v}"));
                if owner.manager == PackageManager::Pacman(PacmanSource::Foreign) {
                    return format!("Installed as a foreign pacman package ({}{version}).", owner.package);
                }
                return format!("Installed by {} ({}{version}).", owner.manager.name(), owner.package);
            }
            Self::Unknown => return "Installation method unknown.".into(),
        };
        format!("Installed with {manager}.")
    }
}

fn writable_parent(path: &Path) -> bool {
    path.parent().is_some_and(writable_directory)
}

fn writable_directory(path: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".nexus-write-check-")
        .tempfile_in(path)
        .is_ok()
}

fn classify(
    agent: Agent,
    bin: &Path,
    real: &Path,
    locations: &InstallContext,
    linux: bool,
    owner: impl FnOnce(&Path) -> Ownership,
) -> InstallMethod {
    use InstallMethod as Method;
    let home = locations.home.as_deref();
    let components: Vec<_> = real.iter().collect();
    let contains = |names: &[&str]| {
        components.windows(names.len()).any(|window| {
            window
                .iter()
                .zip(names)
                .all(|(part, name)| part.eq_ignore_ascii_case(OsStr::new(name)))
        })
    };
    if let Some(kind) = brew_kind(agent, real, locations.brew_prefix.as_deref()) {
        Method::Homebrew(kind)
    } else if real.starts_with("/nix/store") {
        Method::Nix
    } else if contains(&[".volta"]) {
        Method::Volta
    } else if contains(&[".bun", "install", "global"]) || contains(&[".bun", "bin"]) {
        Method::Bun
    } else if contains(&["pnpm", "global"])
        || contains(&[".pnpm-global"])
        || contains(&["pnpm-global"])
        || home.is_some_and(|home| {
            [".local/share/pnpm", "Library/pnpm", "AppData/Local/pnpm"]
                .iter()
                .any(|dir| real.starts_with(home.join(dir)))
        })
    {
        Method::Pnpm
    } else if contains(&[".cargo", "bin"]) {
        Method::Cargo
    } else if contains(&["mise", "installs"]) && !contains(&["mise", "installs", "node"]) {
        Method::Mise
    } else if contains(&["WinGet", "Packages"]) {
        Method::WinGet
    } else if home.is_some_and(|home| {
        real.starts_with(home.join(".local/share/claude/versions")) || real.starts_with(home.join(".claude/local"))
    }) {
        Method::ClaudeInstaller
    } else if let Some(root) = locations
        .codex_home
        .clone()
        .or_else(|| home.map(|home| home.join(".codex")))
        .map(|home| home.join("packages/standalone"))
        .filter(|root| real.starts_with(root))
    {
        Method::CodexInstaller { root }
    } else if home.is_some_and(|home| real.starts_with(home.join(".grok"))) {
        Method::GrokInstaller
    } else if home.is_some_and(|home| bin == home.join(".local/bin/agy") && real.starts_with(home)) {
        Method::AntigravityInstaller
    } else if agent == Agent::Opencode && home.is_some_and(|home| real.starts_with(home.join(".opencode/bin"))) {
        Method::OpencodeInstaller
    } else {
        if linux && (real.starts_with("/usr") || real.starts_with("/opt")) {
            match owner(real) {
                Ownership::Owned(package) => return Method::SystemPackage(package),
                Ownership::Inconclusive => return Method::Unknown,
                Ownership::NotOwned => {}
            }
        }
        if let Some(prefix) = npm_prefix(real) {
            Method::Npm {
                prefix: prefix.to_path_buf(),
            }
        } else if contains(&["mise", "installs"]) {
            Method::Mise
        } else {
            Method::Unknown
        }
    }
}

fn brew_kind(agent: Agent, real: &Path, configured_prefix: Option<&Path>) -> Option<BrewKind> {
    let name = match agent {
        Agent::Claude => "claude-code",
        Agent::Codex => "codex",
        Agent::Grok => "grok",
        Agent::Antigravity => "antigravity",
        Agent::Opencode => "opencode",
    };
    let prefixes = ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"];
    configured_prefix
        .into_iter()
        .chain(prefixes.into_iter().map(Path::new))
        .find_map(|prefix| {
            let mut parts = real.strip_prefix(prefix).ok()?.iter();
            let kind = match parts.next()?.to_str()? {
                "Cellar" => BrewKind::Formula,
                "Caskroom" => BrewKind::Cask,
                _ => return None,
            };
            let package = parts.next()?;
            let expected = package == name || (agent == Agent::Opencode && package == "opencode-v2");
            if !expected || !parts.next()?.to_str()?.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            parts.next()?;
            Some(kind)
        })
}

fn npm_prefix(real: &Path) -> Option<&Path> {
    let library = real
        .ancestors()
        .filter(|dir| dir.file_name() == Some(OsStr::new("node_modules")))
        .filter_map(Path::parent)
        .find(|dir| dir.file_name() == Some(OsStr::new("lib")))?;
    library.parent()
}

#[cfg(windows)]
fn windows_npm_target(shim: &Path) -> Option<(PathBuf, PathBuf)> {
    use std::io::Read as _;

    if !shim.extension()?.eq_ignore_ascii_case("cmd") {
        return None;
    }
    // npm's Windows launcher is a batch file that points into the adjacent node_modules tree.
    let prefix = shim.parent()?;
    let mut script = String::new();
    std::fs::File::open(shim)
        .ok()?
        .take(8192)
        .read_to_string(&mut script)
        .ok()?;
    let (_, target) = script
        .split_once("%dp0%\\node_modules\\")
        .or_else(|| script.split_once("%~dp0\\node_modules\\"))?;
    let (target, _) = target.split_once('"')?;
    let modules = prefix.join("node_modules").canonicalize().ok()?;
    let binary = modules.join(target).canonicalize().ok()?;
    binary.starts_with(&modules).then(|| (prefix.to_path_buf(), binary))
}
#[cfg(target_os = "linux")]
#[path = "install_method/system_owner.rs"]
mod system_owner;

#[cfg(target_os = "linux")]
use system_owner::system_owner;

#[cfg(not(target_os = "linux"))]
fn system_owner(_: &Path) -> Ownership {
    Ownership::Inconclusive
}

#[cfg(test)]
#[path = "install_method/tests.rs"]
mod tests;
