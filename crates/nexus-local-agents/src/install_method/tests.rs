use super::*;

#[test]
fn classifies_package_managers_and_vendor_installers() {
    let home = Path::new("/home/x");
    let context = InstallContext {
        home: Some(home.into()),
        ..InstallContext::default()
    };
    let cases = [
        (
            "/usr/local/Cellar/codex/1/bin/codex",
            InstallMethod::Homebrew(BrewKind::Formula),
        ),
        (
            "/opt/homebrew/Caskroom/codex/1/codex",
            InstallMethod::Homebrew(BrewKind::Cask),
        ),
        ("/nix/store/hash-codex/bin/codex", InstallMethod::Nix),
        (
            "/home/x/.volta/tools/image/packages/codex/node_modules/codex/bin/codex",
            InstallMethod::Volta,
        ),
        (
            "/home/x/.bun/install/global/node_modules/codex/bin/codex",
            InstallMethod::Bun,
        ),
        (
            "/home/x/.local/share/pnpm/global/5/node_modules/codex/bin/codex",
            InstallMethod::Pnpm,
        ),
        (
            "/home/x/.npm-global/lib/node_modules/codex/bin/codex",
            InstallMethod::Npm {
                prefix: home.join(".npm-global"),
            },
        ),
        ("/home/x/.cargo/bin/codex", InstallMethod::Cargo),
        ("/home/x/.local/share/mise/installs/node/bin/codex", InstallMethod::Mise),
        (
            "/home/x/.local/share/mise/installs/node/22/lib/node_modules/@openai/codex/bin/codex",
            InstallMethod::Npm {
                prefix: home.join(".local/share/mise/installs/node/22"),
            },
        ),
        (
            "/home/x/project/node_modules/@openai/codex/bin/codex",
            InstallMethod::Unknown,
        ),
        (
            "/home/x/AppData/Local/Microsoft/WinGet/Packages/Codex/codex.exe",
            InstallMethod::WinGet,
        ),
        ("/home/x/.local/share/claude/versions/2", InstallMethod::ClaudeInstaller),
        ("/home/x/.claude/local/bin/claude", InstallMethod::ClaudeInstaller),
        (
            "/home/x/.codex/packages/standalone/releases/1/codex",
            InstallMethod::CodexInstaller {
                root: home.join(".codex/packages/standalone"),
            },
        ),
        ("/home/x/.grok/bin/grok", InstallMethod::GrokInstaller),
        ("/home/x/.local/bin/agy", InstallMethod::AntigravityInstaller),
        ("/home/x/.local/bin/codex", InstallMethod::Unknown),
        ("/home/x/.opencode/bin/opencode", InstallMethod::OpencodeInstaller),
        ("/home/x/work/Cellar/tools/codex", InstallMethod::Unknown),
        ("/usr/local/Cellar/other/1/bin/codex", InstallMethod::Unknown),
        ("/usr/local/Cellar/codex/bin/codex", InstallMethod::Unknown),
    ];
    for (path, expected) in cases {
        let agent = if path.contains("/.opencode/") {
            Agent::Opencode
        } else {
            Agent::Codex
        };
        let path = Path::new(path);
        assert_eq!(
            classify(agent, path, path, &context, false, |_| panic!("queried {path:?}")),
            expected
        );
    }
}

#[test]
fn system_ownership_takes_precedence_over_an_npm_layout() {
    let bin = Path::new("/usr/bin/codex");
    let real = Path::new("/usr/lib/node_modules/@openai/codex/bin/codex");
    let owner = SystemPackage {
        manager: PackageManager::Pacman(PacmanSource::Repository),
        package: "openai-codex".into(),
        version: None,
    };
    assert_eq!(
        classify(Agent::Codex, bin, real, &InstallContext::default(), true, |_| {
            Ownership::Owned(owner.clone())
        }),
        InstallMethod::SystemPackage(owner)
    );
    assert_eq!(
        classify(Agent::Codex, bin, real, &InstallContext::default(), true, |_| {
            Ownership::NotOwned
        }),
        InstallMethod::Npm { prefix: "/usr".into() }
    );
}

#[test]
fn checks_system_ownership_of_the_resolved_codex_on_linux() {
    let bin = Path::new("/usr/bin/codex");
    let real = Path::new("/usr/lib/openai-codex/bin/codex");
    let method = classify(Agent::Codex, bin, real, &InstallContext::default(), true, |path| {
        assert_eq!(path, real);
        Ownership::Owned(SystemPackage {
            manager: PackageManager::Pacman(PacmanSource::Repository),
            package: "openai-codex".into(),
            version: Some("0.177.4-1".into()),
        })
    });
    assert_eq!(method.description(), "Installed by pacman (openai-codex 0.177.4-1).");
    assert_eq!(
        classify(Agent::Codex, bin, real, &InstallContext::default(), false, |_| panic!(
            "queried ownership"
        )),
        InstallMethod::Unknown
    );
}

#[cfg(unix)]
#[test]
fn resolves_a_symlink_before_classification() {
    let temp = tempfile::tempdir().expect("a fake install folder");
    let target = temp.path().join("Cellar/codex/1.2.3/bin/codex");
    std::fs::create_dir_all(target.parent().expect("the target parent")).expect("the fake Cellar");
    std::fs::write(&target, "").expect("the fake Codex");
    let link = temp.path().join("codex");
    std::os::unix::fs::symlink(target, &link).expect("the launcher points into the Cellar");
    assert_eq!(
        Installation::detect(
            Agent::Codex,
            &link,
            InstallContext {
                brew_prefix: Some(temp.path().into()),
                ..InstallContext::default()
            }
        )
        .method,
        InstallMethod::Homebrew(BrewKind::Formula)
    );
}

#[cfg(windows)]
#[test]
fn detects_an_npm_batch_launcher() {
    let temp = tempfile::tempdir().expect("a fake install folder");
    let package = temp.path().join("node_modules").join("@openai").join("codex");
    std::fs::create_dir_all(&package).expect("the fake npm package");
    std::fs::write(package.join("codex.js"), "").expect("the shim target");
    let launcher = temp.path().join("codex.cmd");
    for shim in [
        r#"@"node" "%dp0%\node_modules\@openai\codex\codex.js" %*"#,
        r#"@"node" "%~dp0\node_modules\@openai\codex\codex.js" %*"#,
    ] {
        std::fs::write(&launcher, shim).expect("the npm launcher");
        assert_eq!(
            Installation::detect(Agent::Codex, &launcher, InstallContext::default()).method,
            InstallMethod::Npm {
                prefix: temp.path().to_path_buf()
            }
        );
    }
}

#[test]
fn inconclusive_ownership_does_not_fall_back_to_npm() {
    let path = Path::new("/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js");
    assert_eq!(
        classify(Agent::Claude, path, path, &InstallContext::default(), true, |_| {
            Ownership::Inconclusive
        }),
        InstallMethod::Unknown
    );
}
