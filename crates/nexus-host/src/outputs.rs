//! A cloud machine's outputs folder (`~/outputs`), copied to Nexus as its files appear, so the person downloads them
//! from the session after the machine sleeps or is gone.
//!
//! - The agents on a cloud machine get the folder in [`ENV`] ([`crate::agent_files::AgentFiles::apply`]), and the
//!   workbench's instructions tell them to save the files the person should keep there.
//! - Every [`TICK`] the task lists the folder. A file is sent once its size and time stayed the same for one tick, so
//!   a file still being written waits. A changed file is sent again; Gateway keeps one file per path, the newest.
//! - What was sent is kept in `<host dir>/outputs.json`, so a restart or a wake sends nothing twice.
//! - For each file, Gateway answers a signed upload link (`POST /v1/cloud/machines/{id}/files`), and the bytes go
//!   straight to Nexus's storage with the headers Gateway named. They never pass through Gateway.
//! - Hidden files and folders, links, and files over [`MAX_BYTES`] are skipped. A failed call waits and retries, from
//!   2 seconds up to 5 minutes. With agent files off on Gateway, the task asks again every 10 minutes.
//!
//! PDF, raster image, audio, video, archive, and Office formats upload with their original bytes. The same applies
//! to non-UTF-8 files, files with NUL bytes (including UTF-16), and files over 8 MiB.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use futures::future::BoxFuture;
use nexus_client::Error;
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncReadExt as _;

use crate::cloud::CloudFile;
use crate::files::Credentials;
use crate::secrets::{Redactor, UNAVAILABLE, UploadSecrets};

/// The variable that names the folder to an agent.
pub const ENV: &str = "NEXUS_OUTPUTS_DIR";
/// The folder, under the person's home.
pub const FOLDER: &str = "outputs";
/// How often the folder is listed.
pub const TICK: Duration = Duration::from_secs(5);
/// Gateway's cap on one file.
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Buffer at most this much to redact UTF-8 text. Larger files and binary formats stream unchanged.
const MAX_TEXT_BYTES: u64 = 8 * 1024 * 1024;
/// The most files one listing reads, and how deep it goes.
const MAX_FILES: usize = 1000;
const MAX_DEPTH: usize = 8;
const FIRST_BACKOFF: Duration = Duration::from_secs(2);
const MOST_BACKOFF: Duration = Duration::from_secs(5 * 60);
const RECHECK: Duration = Duration::from_secs(10 * 60);
const LOOK: Duration = Duration::from_secs(2);

// What the task logs. Fixed texts: none names a file.
const OFF: &str = "nexus-host: agent files are off on Nexus Gateway. Nothing is copied.";
const REFUSED: &str = "nexus-host: Nexus Gateway refused this machine's files. It asks again later.";
const NO_KEY: &str = "nexus-host: a cloud machine without its Nexus key; no files are copied.";

/// `$HOME/outputs`, when the home is known.
pub fn folder() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(FOLDER))
}

/// A file in the folder: its path with `/` between folders, its size and its modification time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified_ms: i64,
}

/// The folder's files, at most [`MAX_FILES`], skipping hidden entries and links.
pub fn list(root: &Path) -> BTreeMap<String, Stamp> {
    let mut out = BTreeMap::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            // `file_type` does not follow a link, so a link is neither a file nor a folder here.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth + 1 < MAX_DEPTH {
                stack.push((path, depth + 1));
            } else if kind.is_file() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                let Some(relative) = relative.to_str() else {
                    continue;
                };
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |at| i64::try_from(at.as_millis()).unwrap_or(i64::MAX));
                out.insert(
                    relative.replace(std::path::MAIN_SEPARATOR, "/"),
                    Stamp {
                        size: meta.len(),
                        modified_ms,
                    },
                );
                if out.len() >= MAX_FILES {
                    return out;
                }
            }
        }
    }
    out
}

/// The MIME type a file's extension names; `application/octet-stream` for any other.
pub fn content_type(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "tex" => "application/x-tex",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// Why a send did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Agent files are off on Gateway.
    Off,
    /// Gateway refused the machine (its token, or the machine is gone).
    Refused,
    /// A call failed; retry later.
    Retry(String),
}

fn failure(error: &Error) -> Failure {
    match error {
        Error::Core(error) if error.code.as_deref() == Some("not_configured") => Failure::Off,
        Error::Core(error) if matches!(error.status, 401 | 403 | 404) => Failure::Refused,
        other => Failure::Retry(other.to_string()),
    }
}

/// Gateway and the storage, as the task uses them.
pub trait Remote: Send + Sync {
    /// Sends one file of the folder.
    fn send<'a>(&'a self, root: &'a Path, path: &'a str, size: u64) -> BoxFuture<'a, Result<(), Failure>>;
    /// Whether the credentials file holds another token than the one this remote last used. A remote that follows no
    /// file answers false, so a refusal waits the whole recheck.
    fn token_changed(&self) -> bool {
        false
    }
}

/// Gateway's answer: where to `PUT` the file, and the headers to send with it.
#[derive(Debug, Deserialize)]
struct Link {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
}

/// Gateway, with the machine's own token, read again for each upload ([`crate::gateway::TokenClient`]).
struct Gateway {
    client: crate::gateway::TokenClient,
    machine_id: String,
    secrets: UploadSecrets,
}

async fn upload_body(
    file: tokio::fs::File,
    size: u64,
    mime: &str,
    redactor: &Redactor,
) -> Result<(u64, reqwest::Body), Failure> {
    let actual = file.metadata().await.map_err(file_error)?.len();
    if actual != size {
        return Err(Failure::Retry("The output file changed before upload.".into()));
    }
    let can_be_text = mime.starts_with("text/")
        || matches!(
            mime,
            "application/octet-stream" | "application/json" | "application/x-tex" | "image/svg+xml"
        );
    if size > MAX_TEXT_BYTES || !can_be_text {
        return Ok((size, reqwest::Body::from(file)));
    }

    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes).await.map_err(file_error)?;
    if bytes.len() as u64 != size {
        return Err(Failure::Retry("The output file changed before upload.".into()));
    }
    if bytes.contains(&0) {
        return Ok((size, bytes.into()));
    }
    match String::from_utf8(bytes) {
        Ok(mut text) => {
            redactor
                .content(&mut text)
                .map_err(|_| Failure::Retry(UNAVAILABLE.into()))?;
            Ok((text.len() as u64, text.into()))
        }
        Err(error) => Ok((size, error.into_bytes().into())),
    }
}

fn file_error(error: std::io::Error) -> Failure {
    Failure::Retry(error.to_string())
}

impl Remote for Gateway {
    fn token_changed(&self) -> bool {
        self.client.token_changed()
    }

    fn send<'a>(&'a self, root: &'a Path, path: &'a str, size: u64) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async move {
            // Before the redaction snapshots: a fresh token joins them, and must not change them mid-upload.
            let client = self.client.client();
            let file = tokio::fs::File::open(root.join(path)).await.map_err(file_error)?;
            let redactor = self
                .secrets
                .snapshot()
                .await
                .map_err(|_| Failure::Retry(UNAVAILABLE.into()))?;
            redactor
                .require_available()
                .map_err(|_| Failure::Retry(UNAVAILABLE.into()))?;
            let mime = content_type(path);
            let (size, body) = upload_body(file, size, mime, &redactor).await?;
            if size > MAX_BYTES {
                return Err(Failure::Retry("The redacted output exceeds the upload limit.".into()));
            }
            // Two names that differ only by a secret can map to the same Gateway path.
            let upload_path = redactor.text(path);
            if !redactor.same_snapshot(
                &self
                    .secrets
                    .snapshot()
                    .await
                    .map_err(|_| Failure::Retry(UNAVAILABLE.into()))?,
            ) {
                return Err(Failure::Retry("Known secret values changed before upload.".into()));
            }
            // Inline, so scripts/api-requirement.mjs reads the operation.
            let answer = client
                .post(
                    &format!("/v1/cloud/machines/{}/files", self.machine_id),
                    json!({ "path": upload_path.as_deref().unwrap_or(path), "size": size, "contentType": mime }),
                )
                .await
                .map_err(|error| failure(&error))?;
            let link: Link = serde_json::from_value(answer).map_err(|error| Failure::Retry(error.to_string()))?;
            // A new secret can change the bytes and the size bound to the signed link.
            if !redactor.same_snapshot(
                &self
                    .secrets
                    .snapshot()
                    .await
                    .map_err(|_| Failure::Retry(UNAVAILABLE.into()))?,
            ) {
                return Err(Failure::Retry("Known secret values changed before upload.".into()));
            }
            let mut request = client.http().put(&link.url).header("content-length", size);
            for (name, value) in &link.headers {
                request = request.header(name.as_str(), value.as_str());
            }
            let sent = request
                .body(body)
                .send()
                .await
                .map_err(|error| Failure::Retry(error.to_string()))?;
            if sent.status().is_success() {
                Ok(())
            } else {
                Err(Failure::Retry(format!("storage answered {}", sent.status())))
            }
        })
    }
}

/// The task's state: the last listing, and what was sent.
pub struct Copier<R> {
    root: PathBuf,
    record: PathBuf,
    remote: R,
    last: BTreeMap<String, Stamp>,
    sent: BTreeMap<String, Stamp>,
}

impl<R: Remote> Copier<R> {
    pub fn new(root: PathBuf, record: PathBuf, remote: R) -> Self {
        let sent = std::fs::read(&record)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, (u64, i64)>>(&bytes).ok())
            .map(|sent| {
                sent.into_iter()
                    .map(|(path, (size, modified_ms))| (path, Stamp { size, modified_ms }))
                    .collect()
            })
            .unwrap_or_default();
        Copier {
            root,
            record,
            remote,
            last: BTreeMap::new(),
            sent,
        }
    }

    /// Lists the folder and sends each file that stayed the same since the last listing and is not sent yet.
    pub async fn round(&mut self) -> Result<usize, Failure> {
        let now = list(&self.root);
        let ready: Vec<(String, Stamp)> = now
            .iter()
            .filter(|(path, stamp)| {
                self.last.get(*path) == Some(*stamp) && self.sent.get(*path) != Some(*stamp) && stamp.size <= MAX_BYTES
            })
            .map(|(path, stamp)| (path.clone(), *stamp))
            .collect();
        self.last = now;
        let mut count = 0;
        for (path, stamp) in ready {
            self.remote.send(&self.root, &path, stamp.size).await?;
            self.sent.insert(path, stamp);
            self.save();
            count += 1;
        }
        Ok(count)
    }

    fn save(&self) {
        let sent: BTreeMap<&String, (u64, i64)> = self
            .sent
            .iter()
            .map(|(path, stamp)| (path, (stamp.size, stamp.modified_ms)))
            .collect();
        if let Ok(bytes) = serde_json::to_vec(&sent) {
            let staged = self.record.with_extension("json.tmp");
            if std::fs::write(&staged, bytes).is_ok() {
                let _ = std::fs::rename(&staged, &self.record);
            }
        }
    }
}

/// Starts once `cloud.json` is there, with the machine's own token, then runs until the host stops.
pub(crate) async fn begin(cloud: PathBuf, credentials: PathBuf, record: PathBuf, secrets: UploadSecrets) {
    let Some(root) = folder() else {
        return;
    };
    let file = loop {
        if let Some(file) = CloudFile::load(&cloud) {
            break file;
        }
        tokio::time::sleep(LOOK).await;
    };
    let Some(saved) = Credentials::load(&credentials) else {
        eprintln!("{NO_KEY}");
        return;
    };
    secrets.values.remember([saved.token.as_str()]);
    let _ = std::fs::create_dir_all(&root);
    let gateway = file
        .gateway_url
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| saved.gateway.clone());
    // A wake rewrites the credentials file with a fresh token: each upload reads it, so the task follows the wake.
    let client = crate::gateway::TokenClient::new(&gateway, Some(saved.token))
        .following(credentials)
        .remembering(secrets.values.clone());
    let copier = Copier::new(
        root,
        record,
        Gateway {
            client,
            machine_id: file.machine_id,
            secrets,
        },
    );
    run(copier).await;
}

/// Runs until the host stops (the caller aborts it): each listing, then the wait its outcome names.
async fn run<R: Remote>(mut copier: Copier<R>) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        let (pause, refused) = match copier.round().await {
            Ok(_) => {
                backoff = FIRST_BACKOFF;
                (TICK, false)
            }
            Err(Failure::Off) => {
                eprintln!("{OFF}");
                (RECHECK, false)
            }
            Err(Failure::Refused) => {
                eprintln!("{REFUSED}");
                (RECHECK, true)
            }
            Err(Failure::Retry(_)) => {
                let now = backoff;
                backoff = (now * 2).min(MOST_BACKOFF);
                (now, false)
            }
        };
        if refused {
            // A wake writes a fresh token and revokes the old: the long recheck ends at once, with a fresh token.
            crate::gateway::refused_wait(pause, || copier.remote.token_changed()).await;
        } else {
            tokio::time::sleep(pause).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<(String, u64)>>,
        fail: Mutex<Option<Failure>>,
    }

    impl Remote for &Fake {
        fn send<'a>(&'a self, _root: &'a Path, path: &'a str, size: u64) -> BoxFuture<'a, Result<(), Failure>> {
            Box::pin(async move {
                if let Some(failure) = self.fail.lock().expect("fail").clone() {
                    return Err(failure);
                }
                self.sent.lock().expect("sent").push((path.to_string(), size));
                Ok(())
            })
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-outputs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("outputs")).expect("dir");
        dir
    }

    #[tokio::test]
    async fn a_file_is_sent_once_it_stops_changing_and_once_only() {
        let dir = scratch("once");
        let root = dir.join("outputs");
        let record = dir.join("outputs.json");
        let fake = Fake::default();
        std::fs::create_dir_all(root.join("paper")).expect("dir");
        std::fs::write(root.join("paper/paper.pdf"), b"%PDF-1.7").expect("write");
        std::fs::write(root.join(".paper.pdf.swp"), b"x").expect("write");

        let mut copier = Copier::new(root.clone(), record.clone(), &fake);
        // First sight: it may still be written.
        assert_eq!(copier.round().await, Ok(0));
        assert_eq!(copier.round().await, Ok(1));
        assert_eq!(copier.round().await, Ok(0));
        assert_eq!(*fake.sent.lock().expect("sent"), [("paper/paper.pdf".to_string(), 8)]);

        // A restart remembers what was sent.
        let mut again = Copier::new(root.clone(), record.clone(), &fake);
        assert_eq!(again.round().await, Ok(0));
        assert_eq!(again.round().await, Ok(0));

        // A changed file is sent again.
        std::fs::write(root.join("paper/paper.pdf"), b"%PDF-1.7 v2").expect("write");
        assert_eq!(again.round().await, Ok(0));
        assert_eq!(again.round().await, Ok(1));
        assert_eq!(
            fake.sent.lock().expect("sent").last(),
            Some(&("paper/paper.pdf".to_string(), 11))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn upload_redacts_the_gateway_path_and_text_bytes_before_sizing() {
        const TOKEN: &str = "fake-output-upload-token";
        let dir = tempfile::tempdir().expect("outputs folder");
        let path = format!("{TOKEN}.txt");
        let contents = format!("report: {TOKEN}");
        std::fs::write(dir.path().join(&path), &contents).expect("write");
        let secrets = UploadSecrets::for_test(dir.path());
        let (url, seen) = crate::test_http::gateway(2, |route, url| {
            if route.starts_with("POST ") {
                json!({ "url": format!("{url}/signed-upload") })
            } else {
                json!({})
            }
        })
        .await;
        let remote = Gateway {
            client: crate::gateway::TokenClient::new(&url, None),
            machine_id: "cm_1".into(),
            secrets: secrets.clone(),
        };
        crate::files::save_private(
            &dir.path().join(nexus_credentials::AGENT_ENV_FILE),
            &format!("GH_TOKEN={TOKEN}\n"),
        )
        .expect("credential file");

        remote
            .send(dir.path(), &path, contents.len() as u64)
            .await
            .expect("upload");

        let [(post, metadata), (put, body)] = seen.await.expect("requests").try_into().expect("two requests");
        assert_eq!(post, "POST /v1/cloud/machines/cm_1/files");
        assert_eq!(put, "PUT /signed-upload");
        assert_eq!(body, b"report: [redacted]");
        let metadata: serde_json::Value = serde_json::from_slice(&metadata).expect("metadata");
        assert_eq!(
            metadata,
            json!({ "path": "[redacted].txt", "size": body.len(), "contentType": "text/plain" })
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&path)).expect("local file"),
            contents
        );
    }

    /// A cloud wake rewrites the credentials file with a fresh token, and the outputs task lives on: each upload
    /// reads the file, so the next one asks Gateway with the fresh token, and that token joins the redaction set.
    #[tokio::test]
    async fn an_upload_follows_the_token_the_credentials_file_holds() {
        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("outputs folder");
        let path = "report.txt";
        std::fs::write(dir.path().join(path), b"report").expect("write");
        let secrets = UploadSecrets::for_test(dir.path());
        let key = dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE);
        let (url, heads) = crate::test_http::gateway_heads(4, |route, url| {
            if route.starts_with("POST ") {
                json!({ "url": format!("{url}/signed-upload") })
            } else {
                json!({})
            }
        })
        .await;
        let saved = |token: &str| Credentials {
            gateway: "https://gateway.invalid".into(),
            token: token.into(),
            org: Some("acme".into()),
            label: "box".into(),
        };
        saved(OLD).save(&key).expect("credentials");
        let remote = Gateway {
            client: crate::gateway::TokenClient::new(&url, Some(OLD.into()))
                .following(key.clone())
                .remembering(secrets.values.clone()),
            machine_id: "cm_1".into(),
            secrets: secrets.clone(),
        };
        remote.send(dir.path(), path, 6).await.expect("first upload");
        saved(FRESH).save(&key).expect("credentials");
        remote.send(dir.path(), path, 6).await.expect("second upload");

        let auths: Vec<String> = heads
            .await
            .expect("Gateway received the requests")
            .into_iter()
            .map(|(head, _)| crate::test_http::authorization(&head))
            .collect();
        // The signed storage link takes its own headers, not the machine's token.
        assert_eq!(
            auths,
            [
                format!("Bearer {OLD}"),
                String::new(),
                format!("Bearer {FRESH}"),
                String::new()
            ]
        );
        assert!(secrets.values.hides(FRESH), "the fresh token is redacted");
    }

    /// A refusal waits the long recheck only while the token stays the same: a wake writes a fresh one, and the next
    /// upload carries it at once.
    #[tokio::test]
    async fn a_refused_upload_retries_at_once_when_a_fresh_token_is_written() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("outputs folder");
        let root = dir.path().join("outputs");
        std::fs::create_dir_all(&root).expect("outputs dir");
        std::fs::write(root.join("report.txt"), b"report").expect("write");
        let key = dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE);
        let saved = Credentials {
            gateway: "https://gateway.invalid".into(),
            token: OLD.into(),
            org: Some("acme".into()),
            label: "box".into(),
        };
        saved.save(&key).expect("credentials");
        let secrets = UploadSecrets::for_test(dir.path());
        let calls = Arc::new(AtomicUsize::new(0));
        let answered = calls.clone();
        let rewrite = key.clone();
        let (url, heads) = crate::test_http::gateway_replies_heads(3, move |route, url| {
            if !route.starts_with("POST ") {
                return (200, json!({}));
            }
            if answered.fetch_add(1, Ordering::SeqCst) == 0 {
                let fresh = Credentials {
                    token: FRESH.into(),
                    ..saved.clone()
                };
                fresh.save(&rewrite).expect("fresh credentials");
                (
                    403,
                    json!({ "error": { "message": "refused", "code": "unauthorized" } }),
                )
            } else {
                (200, json!({ "url": format!("{url}/signed-upload") }))
            }
        })
        .await;
        let remote = Gateway {
            client: crate::gateway::TokenClient::new(&url, Some(OLD.into()))
                .following(key)
                .remembering(secrets.values.clone()),
            machine_id: "cm_1".into(),
            secrets,
        };
        let mut copier = Copier::new(root.clone(), dir.path().join("outputs.json"), remote);
        // As if the folder had been listed once already: the file is ready to send on the first round.
        copier.last = list(&root);
        let task = nexus_task::spawn(run(copier));
        let seen = tokio::time::timeout(Duration::from_secs(2), heads)
            .await
            .expect("a second upload within 2 s, not the 10 minute recheck")
            .expect("Gateway received the requests");
        task.abort();
        let auths: Vec<String> = seen
            .into_iter()
            .map(|(head, _)| crate::test_http::authorization(&head))
            .collect();
        // The signed storage link takes its own headers, not the machine's token.
        assert_eq!(
            auths,
            [format!("Bearer {OLD}"), format!("Bearer {FRESH}"), String::new()]
        );
    }

    #[tokio::test]
    async fn a_failed_send_is_tried_again() {
        let dir = scratch("retry");
        let root = dir.join("outputs");
        let fake = Fake::default();
        std::fs::write(root.join("report.csv"), b"a,b").expect("write");
        let mut copier = Copier::new(root, dir.join("outputs.json"), &fake);
        assert_eq!(copier.round().await, Ok(0));
        *fake.fail.lock().expect("fail") = Some(Failure::Off);
        assert_eq!(copier.round().await, Err(Failure::Off));
        *fake.fail.lock().expect("fail") = None;
        assert_eq!(copier.round().await, Ok(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_types_follow_the_extension() {
        assert_eq!(content_type("paper/paper.PDF"), "application/pdf");
        assert_eq!(content_type("notes"), "application/octet-stream");
        assert_eq!(content_type("data.csv"), "text/csv");
    }
}
