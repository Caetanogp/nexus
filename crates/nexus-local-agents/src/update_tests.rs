use super::*;
use crate::install_method::{InstallContext, SystemPackage};

fn installation(method: InstallMethod) -> Installation {
    Installation {
        method,
        launcher: PathBuf::from("/home/x/bin/agent"),
        binary: PathBuf::from("/home/x/bin/agent"),
        context: InstallContext::default(),
    }
}

#[test]
fn runs_only_writable_matching_installations_and_never_runs_sudo() {
    use InstallMethod as Method;
    let methods = [
        (Method::Homebrew(BrewKind::Formula), &[][..]),
        (Method::Homebrew(BrewKind::Cask), &[][..]),
        (Method::Nix, &[][..]),
        (Method::Volta, &[][..]),
        (Method::Bun, &[][..]),
        (Method::Pnpm, &[][..]),
        (
            Method::Npm {
                prefix: PathBuf::from("/home/x/.npm-global"),
            },
            &[Agent::Claude, Agent::Codex][..],
        ),
        (Method::Cargo, &[][..]),
        (Method::Mise, &[][..]),
        (Method::WinGet, &[][..]),
        (Method::ClaudeInstaller, &[Agent::Claude][..]),
        (
            Method::CodexInstaller {
                root: PathBuf::from("/home/x/.codex/packages/standalone"),
            },
            if cfg!(unix) { &[Agent::Codex][..] } else { &[][..] },
        ),
        (Method::GrokInstaller, &[Agent::Grok][..]),
        (Method::AntigravityInstaller, &[Agent::Antigravity][..]),
        (Method::OpencodeInstaller, &[Agent::Opencode][..]),
        (Method::Unknown, &[][..]),
    ];
    let system_methods = [
        PackageManager::Pacman(PacmanSource::Repository),
        PackageManager::Pacman(PacmanSource::Foreign),
        PackageManager::Pacman(PacmanSource::Unknown),
        PackageManager::Apt,
        PackageManager::Dnf,
        PackageManager::Apk,
    ]
    .map(|manager| {
        (
            Method::SystemPackage(SystemPackage {
                manager,
                package: "test-agent".into(),
                version: Some("1.0".into()),
            }),
            &[][..],
        )
    });
    for (method, runnable) in methods.into_iter().chain(system_methods) {
        for agent in Agent::ALL
            .into_iter()
            .chain([Agent::Grok])
            .collect::<std::collections::HashSet<_>>()
        {
            let readonly = plan(agent, &installation(method.clone()), None, false);
            assert!(matches!(readonly, UpdatePlan::Show { .. }));
            let writable = plan(agent, &installation(method.clone()), None, true);
            assert_eq!(
                matches!(writable, UpdatePlan::Run(_)),
                runnable.contains(&agent),
                "{agent:?} {method:?}"
            );
            if let UpdatePlan::Run(command) = writable {
                let check = |command: &tokio::process::Command| {
                    let command = command.as_std();
                    assert!(!is_elevator(Path::new(command.get_program())));
                    assert!(command.get_args().all(|arg| !is_elevator(Path::new(arg))));
                };
                match command
                    .commands("".as_ref(), |name| Some(Path::new("/tools").join(name)))
                    .expect("the command builds without elevation")
                {
                    Commands::Single(command) => check(&command),
                    Commands::Installer { download, shell, .. } => {
                        check(&download);
                        check(&shell);
                    }
                }
                if !matches!(method, Method::Npm { .. }) {
                    assert!(!matches!(command.action, Action::Npm(_)));
                }
            }
        }
    }
}

#[test]
fn shows_the_arch_package_hint_and_exact_terminal_commands() {
    let method = InstallMethod::SystemPackage(SystemPackage {
        manager: PackageManager::Pacman(PacmanSource::Repository),
        package: "openai-codex".into(),
        version: Some("0.177.4-1".into()),
    });
    assert_eq!(
        plan(Agent::Codex, &installation(method), Some("0.177.4"), true),
        UpdatePlan::Show {
            text: "Codex 0.177.4 comes from the Arch package openai-codex. Update it in your terminal.".into(),
            command: Some("sudo pacman -Syu".into()),
        }
    );
    for (agent, command) in [
        (Agent::Claude, "brew upgrade claude-code"),
        (Agent::Codex, "brew upgrade --cask codex"),
    ] {
        assert!(matches!(
            plan(agent, &installation(InstallMethod::Homebrew(BrewKind::Cask)), None, true),
            UpdatePlan::Show { command: Some(actual), .. } if actual == command
        ));
    }
    assert_eq!(
        plan(Agent::Codex, &installation(InstallMethod::Unknown), None, true),
        UpdatePlan::Show {
            text: "Update Codex the same way you installed it.".into(),
            command: None,
        }
    );
}

#[test]
fn prefers_the_npm_error_to_the_log_location() {
    assert_eq!(
        error_detail(
            "npm error code EACCES\nnpm error You do not have permission\nnpm error A complete log of this run can be found in: /home/x/npm.log"
        ),
        Some("npm error code EACCES")
    );
    assert_eq!(
        error_detail(
            "npm ERR! code E404\nnpm ERR! 404 Not Found - GET https://registry.example.com/fake\nnpm ERR! Check the package name\nnpm ERR! A complete log of this run can be found in:\nnpm ERR!     /home/x/npm.log"
        ),
        Some("npm ERR! 404 Not Found - GET https://registry.example.com/fake")
    );
    assert_eq!(
        error_detail("npm error A complete log of this run can be found in: /home/x/npm.log"),
        None
    );
}

#[test]
fn shows_selectable_commands_for_known_managed_packages() {
    for (agent, method, command) in [
        (
            Agent::Claude,
            InstallMethod::Volta,
            "volta install @anthropic-ai/claude-code@latest",
        ),
        (Agent::Codex, InstallMethod::Bun, "bun add -g @openai/codex@latest"),
        (Agent::Codex, InstallMethod::Pnpm, "pnpm add -g @openai/codex@latest"),
        (
            Agent::Codex,
            InstallMethod::WinGet,
            "winget upgrade --id OpenAI.Codex --exact",
        ),
        (
            Agent::Codex,
            InstallMethod::Homebrew(BrewKind::Formula),
            "brew upgrade codex",
        ),
    ] {
        assert_eq!(
            plan(agent, &installation(method), None, true),
            UpdatePlan::Show {
                text: format!("Update {} in your terminal.", agent.entry().identity.name),
                command: Some(command.into()),
            }
        );
    }
}

#[cfg(unix)]
fn fake_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().expect("the executable parent")).expect("the fake bin folder");
    std::fs::write(path, script).expect("the fake executable contents");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("the fake is executable");
}

#[cfg(unix)]
#[tokio::test]
async fn update_runs_the_detected_binary_and_says_why_it_failed() {
    let temp = tempfile::tempdir().expect("a fake install folder");
    let first = temp.path().join("path-first");
    let detected = temp.path().join(".grok/bin/grok");
    fake_executable(&first.join("grok"), "#!/bin/sh\necho 'ran the PATH copy' >&2\nexit 1");
    fake_executable(
        &detected,
        "#!/bin/sh\n[ \"$1\" = update ] || exit 2\necho 'The detected copy could not update.' >&2\nexit 1",
    );
    let install = Installation::detect(Agent::Grok, &detected, context(temp.path(), None));
    let UpdatePlan::Run(command) = plan_for_installation(Agent::Grok, &install, None) else {
        panic!("the detected Grok should have an Update command");
    };
    assert_eq!(
        command.execute_with_path(&[first]).await,
        Err("The detected copy could not update.".into())
    );
}

#[cfg(unix)]
#[tokio::test]
async fn npm_runs_against_the_detected_prefix() {
    let temp = tempfile::tempdir().expect("a fake install folder");
    let prefix = temp.path().join("npm with spaces");
    let modules = prefix.join("lib/node_modules/@openai/codex");
    let binary = modules.join("codex");
    fake_executable(&binary, "#!/bin/sh\nexit 9");
    let launcher = prefix.join("bin/codex");
    std::fs::create_dir_all(launcher.parent().expect("the launcher parent")).expect("the npm bin folder");
    std::os::unix::fs::symlink(&binary, &launcher).expect("the launcher points into node_modules");
    let npm_dir = temp.path().join("npm-bin");
    fake_executable(
        &npm_dir.join("npm"),
        "#!/bin/sh\n[ \"$1 $2 $3 $5\" = 'i -g --prefix @openai/codex@latest' ] || exit 2\nprintf '%s' \"$4\" >&2\nexit 1",
    );
    let install = Installation::detect(Agent::Codex, &launcher, context(temp.path(), None));
    let UpdatePlan::Run(command) = plan_for_installation(Agent::Codex, &install, None) else {
        panic!("the detected npm install should have an Update command");
    };
    assert_eq!(
        command.execute_with_path(&[npm_dir]).await,
        Err(prefix
            .canonicalize()
            .expect("the npm prefix")
            .to_string_lossy()
            .into_owned())
    );
}

#[cfg(unix)]
#[tokio::test]
async fn codex_installer_uses_the_detected_launcher_folder_and_codex_home() {
    let temp = tempfile::tempdir().expect("a fake install folder");
    let bin_dir = temp.path().join("bin");
    let codex_home = temp.path().join("codex home");
    let binary = codex_home.join("packages/standalone/releases/1/codex");
    let launcher = bin_dir.join("codex");
    fake_executable(&binary, "#!/bin/sh\nexit 9");
    std::fs::create_dir_all(&bin_dir).expect("the launcher folder");
    std::os::unix::fs::symlink(binary, &launcher).expect("the launcher points to the standalone release");
    fake_executable(
        &bin_dir.join("curl"),
        "#!/bin/sh\necho 'ran the launcher folder copy' >&2\nexit 1",
    );
    let tools = temp.path().join("tools");
    fake_executable(
        &tools.join("curl"),
        r#"#!/bin/sh
printf '%s\n' 'printf "%s|%s" "$CODEX_INSTALL_DIR" "$CODEX_HOME" >&2' 'exit 1'
"#,
    );
    std::os::unix::fs::symlink("/bin/sh", tools.join("sh")).expect("the interpreter for the fake installer");
    let install = Installation::detect(Agent::Codex, &launcher, context(temp.path(), Some(&codex_home)));
    let UpdatePlan::Run(command) = plan_for_installation(Agent::Codex, &install, None) else {
        panic!("the standalone Codex should have an Update command");
    };
    let codex_home = codex_home.canonicalize().expect("the Codex home");
    assert_eq!(
        command.execute(vec![tools]).await,
        Err(format!("{}|{}", bin_dir.display(), codex_home.display()))
    );
}

#[cfg(unix)]
fn context(home: &Path, codex_home: Option<&Path>) -> InstallContext {
    InstallContext::from_env(
        &|key| match key {
            "HOME" => Some(home.to_string_lossy().into_owned()),
            "CODEX_HOME" => codex_home.map(|path| path.to_string_lossy().into_owned()),
            _ => None,
        },
        Vec::new(),
    )
}

#[test]
fn rejects_a_changed_installation_even_when_the_binary_did_not_move() {
    let install = installation(InstallMethod::Npm {
        prefix: "/home/x".into(),
    });
    let UpdatePlan::Run(command) = plan(Agent::Codex, &install, None, true) else {
        panic!("writable npm should run");
    };
    assert!(command.check_installation(&install).is_ok());
    let current = installation(InstallMethod::SystemPackage(SystemPackage {
        manager: PackageManager::Pacman(PacmanSource::Repository),
        package: "openai-codex".into(),
        version: None,
    }));
    assert!(command.check_installation(&current).is_err());
    assert!(
        matches!(plan(Agent::Codex, &current, None, false), UpdatePlan::Show { command: Some(command), .. } if command == "sudo pacman -Syu")
    );
}

#[test]
fn rejects_elevation_at_command_construction() {
    for tool in ["sudo", "doas", "pkexec", "sudo.exe"] {
        assert!(updater(&Path::new("/tools").join(tool), "".as_ref()).is_err());
    }
}

#[cfg(unix)]
#[test]
fn npm_requires_the_prefix_bin_even_for_a_launcher_elsewhere() {
    let temp = tempfile::tempdir().expect("a fake install");
    let prefix = temp.path().join("npm");
    let target = prefix.join("lib/node_modules/@openai/codex/bin/codex");
    fake_executable(&target, "#!/bin/sh\nexit 1");
    let launcher = temp.path().join("codex");
    std::os::unix::fs::symlink(target, &launcher).expect("an external launcher");
    let install = Installation::detect(Agent::Codex, &launcher, context(temp.path(), None));
    assert!(matches!(install.method, InstallMethod::Npm { .. }));
    assert!(matches!(
        plan_for_installation(Agent::Codex, &install, None),
        UpdatePlan::Show { .. }
    ));
    std::fs::create_dir(prefix.join("bin")).expect("the npm prefix bin");
    assert!(matches!(
        plan_for_installation(Agent::Codex, &install, None),
        UpdatePlan::Run(_)
    ));
}

#[test]
fn opencode_installer_runs_upgrade_against_the_launcher() {
    let install = installation(InstallMethod::OpencodeInstaller);
    let UpdatePlan::Run(command) = plan(Agent::Opencode, &install, None, true) else {
        panic!("the writable OpenCode installer should run");
    };
    let Commands::Single(command) = command.commands("".as_ref(), |_| None).expect("the native command") else {
        panic!("expected one command");
    };
    assert_eq!(Path::new(command.as_std().get_program()), install.launcher);
    assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), ["upgrade"]);
}

#[test]
fn package_managed_opencode_has_manual_update_commands() {
    let mut brew = installation(InstallMethod::Homebrew(BrewKind::Formula));
    brew.binary = "/opt/homebrew/Cellar/opencode-v2/2.5.1/bin/opencode".into();
    assert!(matches!(
        plan(Agent::Opencode, &brew, Some("2.5.1"), true),
        UpdatePlan::Show { command: Some(command), .. } if command == "brew upgrade opencode-v2"
    ));

    let npm = installation(InstallMethod::Npm {
        prefix: "/home/x/npm".into(),
    });
    for (version, package) in [("1.19.3", "opencode-ai"), ("2.5.1", "@opencode/cli")] {
        assert!(matches!(
            plan(Agent::Opencode, &npm, Some(version), true),
            UpdatePlan::Show { command: Some(command), .. }
                if command == format!("npm update -g --prefix '/home/x/npm' {package}")
        ));
    }
}

#[cfg(unix)]
#[test]
fn foreign_packages_show_only_available_helper_examples() {
    let temp = tempfile::tempdir().expect("a fake PATH");
    fake_executable(&temp.path().join("yay"), "#!/bin/sh\nexit 1");
    let mut install = installation(InstallMethod::SystemPackage(SystemPackage {
        manager: PackageManager::Pacman(PacmanSource::Foreign),
        package: "codex-custom".into(),
        version: None,
    }));
    let UpdatePlan::Show { text, command } = plan(Agent::Codex, &install, None, true) else {
        panic!("foreign package should be manual");
    };
    assert!(text.contains("AUR helper or makepkg"));
    assert_eq!(command, None);
    install.context.path.push(temp.path().into());
    assert!(
        matches!(plan(Agent::Codex, &install, None, true), UpdatePlan::Show { command: Some(command), .. } if command.contains("yay -Syu") && !command.contains("paru") && !command.contains("sudo"))
    );
}
