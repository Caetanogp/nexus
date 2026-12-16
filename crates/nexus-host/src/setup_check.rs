//! A setup check: Gateway made this cloud machine to check a project's setup on a clean machine. `cloud.json` then has
//! `"check": { "projectId", "version", "script" }`: the project, the setup version it checks (null: the project has
//! no saved script), and that version's script. The machine's own setup ([`crate::cloud`]) clones the project's
//! repositories and runs the script in the project's folder, or the Nexus default when there is none. The host tells
//! Gateway how it went, with the machine's own Nexus token:
//!
//! `POST /v1/projects/{projectId}/setup/status` with `{ "machineId", "version", "status", "commit"?, "failedStep"? }`.
//!
//! `verifying` when it starts, then `ok` with the primary's commit, or `failed` with the step that failed, in plain
//! words. A failed clone has no commit. A setup is never required: a project with no saved script runs the default,
//! and a ready setup is `ok`. Gateway deletes the machine once it has the answer.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use nexus_client::Client;
use nexus_workbench::cloud_setup::{FailureReport, ReportOutput};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cloud::{CloudFile, Sources};
use crate::files::Credentials;
use crate::secrets::{Redactor, UNAVAILABLE, Unavailable, UploadSecrets};
use crate::server::Server;

/// `cloud.json`'s `check`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckFile {
    pub project_id: String,
    #[serde(default)]
    pub version: Option<i32>,
    #[serde(default)]
    pub script: Option<String>,
}

/// How often the host looks at the setup while it runs.
const LOOK: Duration = Duration::from_secs(5);
/// The host stops looking after this; Gateway fails a check with no answer on its own.
const GIVE_UP: Duration = Duration::from_secs(65 * 60);
/// The longest step Gateway keeps.
const MAX_STEP: usize = 500;

/// How the check ended, as Gateway takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub commit: Option<String>,
    pub step: Option<String>,
    output: Option<Arc<ReportOutput>>,
}

/// Where the setup stands, as the check reads it.
pub enum Seen<'a> {
    Running,
    /// Ready, in `folder`: the saved script, or the Nexus default, ran.
    Ready {
        folder: &'a Path,
    },
    /// Failed with a report. The folder is present when the clone stands.
    Failed {
        report: &'a FailureReport,
        folder: Option<&'a Path>,
    },
    /// Gateway gave no access to the repository.
    Withdrawn,
}

/// The outcome for what the setup shows. `commit` reads a folder's checked-out commit. None while it runs.
pub fn outcome(seen: Seen, repo: &str, commit: &dyn Fn(&Path) -> Option<String>) -> Option<Outcome> {
    Some(match seen {
        Seen::Running => return None,
        Seen::Ready { folder } => Outcome {
            ok: true,
            commit: commit(folder),
            step: None,
            output: None,
        },
        Seen::Failed { report, folder } => Outcome {
            ok: false,
            commit: folder.and_then(commit),
            step: Some(match folder {
                Some(_) => format!("Running the setup script: {}", report.reason),
                None => format!("Cloning {repo}: {}", report.reason),
            }),
            output: report.output.clone(),
        },
        Seen::Withdrawn => Outcome {
            ok: false,
            commit: None,
            step: Some(format!("Cloning {repo}: Nexus could not get access to the repository")),
            output: None,
        },
    })
}

/// One line, trimmed, at most [`MAX_STEP`] characters.
pub fn one_line(step: &str) -> String {
    let line = step.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(MAX_STEP).collect::<String>().trim().to_string()
}

/// The report's body.
pub fn body(machine_id: &str, check: &CheckFile, outcome: Option<&Outcome>) -> Value {
    let mut body = json!({ "machineId": machine_id, "version": check.version });
    match outcome {
        None => body["status"] = json!("verifying"),
        Some(outcome) => {
            body["status"] = json!(if outcome.ok { "ok" } else { "failed" });
            if let Some(commit) = &outcome.commit {
                body["commit"] = json!(commit);
            }
            if let Some(step) = outcome.step.as_deref().map(one_line).filter(|step| !step.is_empty()) {
                body["failedStep"] = json!(step);
            }
        }
    }
    body
}

/// A commit as Gateway takes it: 7 to 64 lowercase hex digits.
fn commit_shape(commit: &str) -> bool {
    (7..=64).contains(&commit.len()) && commit.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// The commit checked out in `folder`.
fn head(folder: &Path) -> Option<String> {
    let output = nexus_workbench::process::command("git")
        .arg("-C")
        .arg(folder)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    let commit = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && commit_shape(&commit)).then_some(commit)
}

/// Runs the check's reports while the machine's setup runs: `verifying` first, then how it ended. Returns at once when
/// `file` names no check.
pub(crate) async fn watch(
    server: Arc<Server>,
    sources: Sources,
    file: CloudFile,
    repo: String,
    secrets: UploadSecrets,
) {
    let Some(check) = file.check.clone() else {
        return;
    };
    let started = std::time::Instant::now();
    let mut said_verifying = false;
    loop {
        let view = server.api.cloud_setup();
        let folder = server.api.cloud_setup_folder();
        let failure = server.api.cloud_setup_failure_report();
        let seen = match view.state {
            "ready" => match &folder {
                Some((folder, _)) => Seen::Ready { folder },
                None => Seen::Running,
            },
            "failed" => match &failure {
                Some(report) => Seen::Failed {
                    report,
                    folder: folder
                        .as_ref()
                        .filter(|(_, kept)| *kept)
                        .map(|(folder, _)| folder.as_path()),
                },
                None => Seen::Running,
            },
            // Idle once claimed: Gateway withdrew the repository's access.
            "idle" if said_verifying => Seen::Withdrawn,
            _ => Seen::Running,
        };
        match outcome(seen, &repo, &head) {
            Some(outcome) => {
                send(&sources, &file, &check, Some(&outcome), &secrets).await;
                return;
            }
            None if !said_verifying => {
                send(&sources, &file, &check, None, &secrets).await;
                said_verifying = true;
            }
            None => {}
        }
        if started.elapsed() > GIVE_UP {
            return;
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Sends a report, a few times when Gateway does not answer. Gateway's refusal is only logged.
async fn send(
    sources: &Sources,
    file: &CloudFile,
    check: &CheckFile,
    outcome: Option<&Outcome>,
    secrets: &UploadSecrets,
) {
    let Some(credentials) = Credentials::load(&sources.credentials) else {
        eprintln!("nexus-host: a setup check without the machine's Nexus key; no report");
        return;
    };
    let gateway = file
        .gateway_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| credentials.gateway.clone());
    let client = Client::new(crate::gateway::client_options(
        &gateway,
        Some(credentials.token.clone()),
    ));
    secrets.values.remember([credentials.token.as_str()]);
    send_report(&client, &file.machine_id, check, outcome, secrets).await;
}

async fn send_report(
    client: &Client,
    machine_id: &str,
    check: &CheckFile,
    outcome: Option<&Outcome>,
    secrets: &UploadSecrets,
) {
    for attempt in 0..5u32 {
        let Ok(redactor) = secrets.snapshot().await else {
            eprintln!("nexus-host: setup report withheld. {UNAVAILABLE}");
            return;
        };
        let report = outcome.cloned();
        let Ok(Ok(report)) = tokio::task::spawn_blocking(move || redact_report(report, &redactor)).await else {
            eprintln!("nexus-host: setup report withheld. {UNAVAILABLE}");
            return;
        };
        let body = body(machine_id, check, report.as_ref());
        // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/projects/{}/setup/status`).
        match client
            .post(&format!("/v1/projects/{}/setup/status", check.project_id), body)
            .await
        {
            Ok(_) => return,
            Err(nexus_client::Error::Core(core)) => {
                eprintln!("nexus-host: Gateway refused the setup check's report: {}", core.message);
                return;
            }
            Err(error) => {
                eprintln!("nexus-host: could not send the setup check's report: {error}");
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt + 1))).await;
            }
        }
    }
}

fn redact_report(mut report: Option<Outcome>, redactor: &Redactor) -> Result<Option<Outcome>, Unavailable> {
    redactor.require_available()?;
    if let Some(outcome) = &mut report
        && let Some(step) = &mut outcome.step
    {
        redactor.content(step)?;
        if let Some(output) = outcome.output.take() {
            let (mut stderr, mut stdout) = (output.stderr.clone(), output.stdout.clone());
            redactor.content(&mut stderr)?;
            redactor.content(&mut stdout)?;
            *step = one_line(step);
            for stream in [&stderr, &stdout] {
                let remaining = MAX_STEP.saturating_sub(step.chars().count() + 1);
                let tail: String = stream
                    .split_whitespace()
                    .rev()
                    .flat_map(|word| word.chars().rev().chain(std::iter::once(' ')))
                    .take(remaining)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                if !tail.trim_start().is_empty() {
                    step.push(' ');
                    step.push_str(tail.trim_start());
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn setup_status_redacts_captured_output_before_bounding_the_step() {
        const TOKEN: &str = "fake-setup-token-with-spaces   kept";
        let directory = tempfile::tempdir().expect("host folder");
        let secrets = UploadSecrets::for_test(directory.path());
        crate::files::save_private(
            &directory.path().join(nexus_credentials::AGENT_ENV_FILE),
            &format!("GH_TOKEN={TOKEN}\n"),
        )
        .expect("credential file");
        let (url, seen) = crate::test_http::gateway(1, |_, _| json!({})).await;
        let client = Client::new(crate::gateway::client_options(&url, None));
        let prefix = "x".repeat(199);
        let step = format!("{prefix}{TOKEN}");
        let outcome = Outcome {
            ok: false,
            commit: None,
            step: Some(step.clone()),
            output: None,
        };

        send_report(&client, "cm_1", &check(), Some(&outcome), &secrets).await;

        let [(route, bytes)] = seen.await.expect("requests").try_into().expect("one request");
        assert_eq!(route, "POST /v1/projects/prj_1/setup/status");
        let body: Value = serde_json::from_slice(&bytes).expect("report JSON");
        assert_eq!(body["failedStep"], format!("{prefix}[redacted]"));
        assert_eq!(outcome.step.as_deref(), Some(step.as_str()));
    }

    fn check() -> CheckFile {
        CheckFile {
            project_id: "prj_1".into(),
            version: Some(2),
            script: None,
        }
    }

    /// A ready setup is `ok`, with or without a saved script: with none, the Nexus default ran.
    #[test]
    fn a_ready_setup_is_ok_on_its_commit_without_a_saved_script() {
        let commit = |_: &Path| Some("abcdef1".to_string());
        let ready = outcome(
            Seen::Ready {
                folder: Path::new("/home/user/web"),
            },
            "acme/web",
            &commit,
        );
        let ready = ready.unwrap_or_else(|| panic!("ended"));
        let unsaved = CheckFile {
            version: None,
            ..check()
        };
        assert_eq!(
            body("cm_1", &unsaved, Some(&ready)),
            json!({ "machineId": "cm_1", "version": null, "status": "ok", "commit": "abcdef1" })
        );
        assert_eq!(
            body("cm_1", &check(), Some(&ready)),
            json!({ "machineId": "cm_1", "version": 2, "status": "ok", "commit": "abcdef1" })
        );
    }

    #[test]
    fn each_failure_names_its_step() {
        let commit = |_: &Path| Some("abcdef1".to_string());
        let folder = Path::new("/home/user/web");
        let script = outcome(
            Seen::Failed {
                report: &FailureReport {
                    reason: "The project's setup script could not run as its own user: sudo is missing".into(),
                    output: None,
                },
                folder: Some(folder),
            },
            "acme/web",
            &commit,
        );
        let script = script.unwrap_or_else(|| panic!("ended"));
        let sent = body("cm_1", &check(), Some(&script));
        assert_eq!(sent["status"], "failed");
        assert_eq!(sent["commit"], "abcdef1");
        assert_eq!(
            sent["failedStep"],
            "Running the setup script: The project's setup script could not run as its own user: sudo is missing"
        );
        let clone = outcome(
            Seen::Failed {
                report: &FailureReport {
                    reason: "Repository not found.".into(),
                    output: None,
                },
                folder: None,
            },
            "acme/web",
            &commit,
        );
        let sent = body("cm_1", &check(), clone.as_ref());
        assert_eq!(sent.get("commit"), None);
        assert_eq!(sent["failedStep"], "Cloning acme/web: Repository not found.");
        assert!(outcome(Seen::Running, "acme/web", &commit).is_none());
        let withdrawn = outcome(Seen::Withdrawn, "acme/web", &commit).unwrap_or_else(|| panic!("ended"));
        assert_eq!(withdrawn.commit, None);
    }

    #[tokio::test]
    async fn setup_report_keeps_stderr_after_long_stdout() {
        const TOKEN: &str = "fake-setup-diagnostic-token";
        let dir = tempfile::tempdir().expect("host folder");
        let secrets = UploadSecrets::for_test(dir.path());
        secrets.values.remember([TOKEN]);
        let failure = FailureReport {
            reason: "The project's setup script failed".into(),
            output: Some(Arc::new(ReportOutput {
                stdout: format!("{}\nlast stdout line", "npm progress\n".repeat(1_000)),
                stderr: format!(
                    "{}\nnpm ERR! missing script: {TOKEN}",
                    "npm stderr progress\n".repeat(100)
                ),
            })),
        };
        let report = outcome(
            Seen::Failed {
                report: &failure,
                folder: Some(Path::new("/project")),
            },
            "test/project",
            &|_| None,
        );
        let (url, requests) = crate::test_http::gateway(1, |_, _| json!({})).await;
        let client = Client::new(crate::gateway::client_options(&url, None));
        send_report(&client, "cm_1", &check(), report.as_ref(), &secrets).await;

        let [(_, bytes)] = requests.await.expect("requests").try_into().expect("one request");
        let sent: Value = serde_json::from_slice(&bytes).expect("report JSON");
        let step = sent["failedStep"].as_str().expect("failure step");
        assert!(step.ends_with("npm ERR! missing script: [redacted]"));
        assert!(!step.contains(TOKEN));
        assert!(step.chars().count() <= MAX_STEP);
    }

    #[test]
    fn clone_failure_report_keeps_its_reason() {
        let setup = nexus_workbench::cloud_setup::Setup::default();
        setup.fail("Repository not found.".into());
        let failure = setup.failure_report().expect("clone failure");
        let report = outcome(
            Seen::Failed {
                report: &failure,
                folder: None,
            },
            "test/project",
            &|_| None,
        );
        assert_eq!(
            body("cm_1", &check(), report.as_ref())["failedStep"],
            "Cloning test/project: Repository not found."
        );
    }

    #[test]
    fn the_first_report_is_verifying_and_a_step_is_bounded() {
        assert_eq!(
            body("cm_1", &check(), None),
            json!({ "machineId": "cm_1", "version": 2, "status": "verifying" })
        );
        assert_eq!(one_line(&"x".repeat(600)).chars().count(), MAX_STEP);
        assert_eq!(one_line("  a\n b  "), "a b");
        assert!(commit_shape("abcdef1"));
        assert!(!commit_shape("ABCDEF1"));
        assert!(!commit_shape("abc"));
    }
}
