use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use super::{Ownership, PackageManager, PacmanSource, SystemPackage};

const QUERY_TIMEOUT: Duration = Duration::from_secs(1);

type QueryOutput = (Option<i32>, String, String);

fn query(program: &str, args: &[&OsStr]) -> Option<QueryOutput> {
    let mut command = crate::command(Path::new(program));
    command.args(args).env("LC_ALL", "C");
    crate::run_with_deadline(command, QUERY_TIMEOUT)
}

pub(super) fn system_owner(path: &Path) -> Ownership {
    // Ownership decides whether Nexus runs an update or shows manual guidance, so query the host package database.
    // Current distros install these tools at fixed paths. The desktop PATH can differ from the terminal PATH.
    // PATH may select a wrapper in ~/.local/bin, a container shim, or a script instead of the system tool.
    // If no manager answers conclusively, return Inconclusive and show manual guidance.
    // Add each new manager's fixed path, owner query, and parser here. Keep lookup independent of PATH.
    let mut answer = None;
    for (manager, program) in [
        (PackageManager::Pacman(PacmanSource::Unknown), "/usr/bin/pacman"),
        (PackageManager::Apt, "/usr/bin/dpkg"),
        (PackageManager::Dnf, "/usr/bin/rpm"),
        (PackageManager::Apk, "/sbin/apk"),
        (PackageManager::Apk, "/usr/sbin/apk"),
        (PackageManager::Apk, "/usr/bin/apk"),
    ] {
        match Path::new(program).try_exists() {
            Ok(false) => continue,
            Err(_) => {
                answer = Some(Ownership::Inconclusive);
                continue;
            }
            Ok(true) => {}
        }
        match owner_with(manager, path, |tool, args| query(tool.unwrap_or(program), args)) {
            owned @ Ownership::Owned(_) => return owned,
            Ownership::NotOwned => {
                answer.get_or_insert(Ownership::NotOwned);
            }
            Ownership::Inconclusive => answer = Some(Ownership::Inconclusive),
        }
    }
    answer.unwrap_or(Ownership::Inconclusive)
}

fn owner_with(
    manager: PackageManager,
    path: &Path,
    query: impl Fn(Option<&str>, &[&OsStr]) -> Option<QueryOutput>,
) -> Ownership {
    let Some(requested) = path.to_str() else {
        return Ownership::Inconclusive;
    };
    let path = path.as_os_str();
    let (args, no_owner): (&[&OsStr], &str) = match manager {
        PackageManager::Pacman(_) => (&["-Qo".as_ref(), "--".as_ref(), path], "No package owns "),
        PackageManager::Apt => (&["-S".as_ref(), "--".as_ref(), path], "no path found matching pattern "),
        PackageManager::Dnf => (
            &[
                "-qf".as_ref(),
                "--qf".as_ref(),
                "%{NAME} %{VERSION}-%{RELEASE}".as_ref(),
                "--".as_ref(),
                path,
            ],
            "is not owned by any package",
        ),
        PackageManager::Apk => (
            &["info".as_ref(), "--who-owns".as_ref(), path],
            "Could not find owner package",
        ),
    };
    let Some((status, output, stderr)) = query(None, args) else {
        return Ownership::Inconclusive;
    };
    match status {
        Some(0) => parse_owner(manager, requested, &output, query).map_or(Ownership::Inconclusive, Ownership::Owned),
        Some(1) if output.contains(no_owner) || stderr.contains(no_owner) => Ownership::NotOwned,
        _ => Ownership::Inconclusive,
    }
}

fn parse_owner(
    mut manager: PackageManager,
    requested: &str,
    output: &str,
    query: impl Fn(Option<&str>, &[&OsStr]) -> Option<QueryOutput>,
) -> Option<SystemPackage> {
    let line = output.lines().next()?.trim();
    let (package, version) = match manager {
        PackageManager::Pacman(_) => {
            let (file, installed) = line.split_once(" is owned by ")?;
            if file != requested {
                return None;
            }
            let mut fields = installed.split_whitespace();
            let package = fields.next()?;
            let confirms = |flag: &str| {
                query(None, &[flag.as_ref(), "--".as_ref(), package.as_ref()]).is_some_and(|(status, output, _)| {
                    status == Some(0) && output.split_whitespace().next() == Some(package)
                })
            };
            let origin = if confirms("-Qm") {
                PacmanSource::Foreign
            } else if confirms("-Qn") {
                PacmanSource::Repository
            } else {
                PacmanSource::Unknown
            };
            manager = PackageManager::Pacman(origin);
            (package, fields.next().map(str::to_owned))
        }
        PackageManager::Apt => {
            let package = output.lines().find_map(|line| {
                if line.starts_with("diversion by ") || line.starts_with("local diversion ") {
                    return None;
                }
                let (package, file) = line.split_once(": ")?;
                (file == requested).then_some(package)
            })?;
            let package = package.split(", ").next()?;
            let version = query(
                Some("/usr/bin/dpkg-query"),
                &["-W".as_ref(), "-f=${Version}".as_ref(), "--".as_ref(), package.as_ref()],
            )
            .and_then(|(status, output, _)| (status == Some(0)).then(|| output.trim().to_owned()));
            (package.split_once(':').map_or(package, |(name, _)| name), version)
        }
        PackageManager::Dnf => {
            let mut fields = line.split_whitespace();
            (fields.next()?, fields.next().map(str::to_owned))
        }
        PackageManager::Apk => {
            let (file, installed) = line.split_once(" is owned by ")?;
            if file != requested {
                return None;
            }
            let (name_and_version, release) = installed.rsplit_once("-r")?;
            if release.is_empty() || !release.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let i = name_and_version.rfind('-')?;
            (&installed[..i], Some(installed[i + 1..].to_owned()))
        }
    };
    if package.is_empty() {
        return None;
    }
    Some(SystemPackage {
        manager,
        package: package.to_owned(),
        version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stdout(text: &str) -> Option<QueryOutput> {
        Some((Some(0), text.into(), String::new()))
    }

    #[test]
    fn distinguishes_foreign_repository_and_unverified_pacman_packages() {
        for (origin, confirmed_by) in [
            (PacmanSource::Foreign, Some("-Qm")),
            (PacmanSource::Repository, Some("-Qn")),
            (PacmanSource::Unknown, None),
        ] {
            let result = owner_with(
                PackageManager::Pacman(PacmanSource::Unknown),
                Path::new("/usr/bin/codex"),
                |tool, args| {
                    assert!(tool.is_none());
                    match args[0].to_str() {
                        Some("-Qo") => stdout("/usr/bin/codex is owned by openai-codex 0.177.4-1"),
                        flag @ Some("-Qm" | "-Qn") => {
                            assert_eq!(args[2], "openai-codex");
                            if flag == confirmed_by {
                                stdout("openai-codex 0.177.4-1")
                            } else {
                                None
                            }
                        }
                        other => panic!("unexpected pacman query {other:?}"),
                    }
                },
            );
            assert_eq!(
                result,
                Ownership::Owned(SystemPackage {
                    manager: PackageManager::Pacman(origin),
                    package: "openai-codex".into(),
                    version: Some("0.177.4-1".into()),
                })
            );
        }
    }

    #[test]
    fn only_an_explicit_no_owner_response_allows_npm_fallback() {
        let manager = PackageManager::Pacman(PacmanSource::Unknown);
        let path = Path::new("/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js");
        let locations = super::super::InstallContext::default();
        let method = |response: Option<QueryOutput>| {
            super::super::classify(nexus_agents::Agent::Claude, path, path, &locations, true, |path| {
                owner_with(manager, path, |_, _| response.clone())
            })
        };
        assert_eq!(method(None), super::super::InstallMethod::Unknown);
        assert_eq!(
            method(Some((Some(1), String::new(), "database could not be opened".into()))),
            super::super::InstallMethod::Unknown
        );
        assert_eq!(
            method(Some((
                Some(1),
                String::new(),
                format!("error: No package owns {}", path.display())
            ))),
            super::super::InstallMethod::Npm { prefix: "/usr".into() }
        );
    }

    #[test]
    fn reads_owner_responses_and_skips_dpkg_diversions() {
        let cases = [
            (
                PackageManager::Apt,
                "diversion by foo from: /usr/bin/codex\nlocal diversion from: /usr/bin/codex\nopenai-codex:amd64: /usr/bin/codex",
                "openai-codex",
                "0.177.4-2",
            ),
            (
                PackageManager::Dnf,
                "openai-codex 0.177.4-3.fc43",
                "openai-codex",
                "0.177.4-3.fc43",
            ),
            (
                PackageManager::Apk,
                "/usr/bin/codex is owned by openai-2-codex-0.177.4-r0",
                "openai-2-codex",
                "0.177.4-r0",
            ),
        ];
        for (manager, output, package, version) in cases {
            let result = owner_with(manager, Path::new("/usr/bin/codex"), |tool, args| {
                if let Some(tool) = tool {
                    assert_eq!(tool, "/usr/bin/dpkg-query");
                    assert_eq!(args.last(), Some(&OsStr::new("openai-codex:amd64")));
                    stdout("0.177.4-2")
                } else {
                    stdout(output)
                }
            });
            assert_eq!(
                result,
                Ownership::Owned(SystemPackage {
                    manager,
                    package: package.into(),
                    version: Some(version.into()),
                })
            );
        }
    }
}
