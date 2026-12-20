use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use lsp_types::{
    Diagnostic, DiagnosticOptions, DiagnosticServerCapabilities, DocumentDiagnosticReport, InitializeResult,
    PositionEncodingKind, PublishDiagnosticsParams, TextDocumentContentChangeEvent, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncSaveOptions,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command as Process};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout};
use url::Url;

use super::{Command, DiagnosticBatch, Feature, Guard, OpenFile, QueryError, QueryResult, ServerKind, text};

const STARTUP: Duration = Duration::from_secs(15);
const JAVA_STARTUP: Duration = Duration::from_secs(45);
const QUERY: Duration = Duration::from_secs(5);
const FORMAT_QUERY: Duration = Duration::from_secs(12);
const DIAGNOSTIC_DELAY: Duration = Duration::from_millis(400);
const DIAGNOSTIC_QUERY: Duration = Duration::from_secs(20);
const IO: Duration = Duration::from_secs(3);
const SHUTDOWN: Duration = Duration::from_secs(1);
const MAX_HEADER: usize = 8 * 1024;
const MAX_MESSAGE: usize = 16 * 1024 * 1024;

pub(super) async fn run(
    kind: ServerKind,
    root: &Path,
    mut commands: mpsc::UnboundedReceiver<Command>,
    valid: Guard,
) -> Result<()> {
    // Use the same user PATH as the app's external editor launcher. Resolve only on absolute PATH entries.
    let path = crate::code_run::agent_env().remove("PATH").unwrap_or_default();
    let directories = std::env::split_paths(&path)
        .filter(|part| part.is_absolute())
        .collect::<Vec<_>>();
    let Some(program) = executable(kind.program(), &directories) else {
        return Ok(());
    };
    if commands.is_closed() || !valid() {
        return Ok(());
    }
    let java_state = (kind == ServerKind::Java)
        .then(|| tempfile::Builder::new().prefix("nexus-jdtls-").tempdir())
        .transpose()
        .context("prepare the Java language server workspace")?;
    let mut process = Process::new(program);
    process
        .args(kind.args())
        .current_dir(root)
        .env("PATH", std::env::join_paths(directories)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(state) = &java_state {
        // Eclipse locks its data directory and writes its own configuration.
        process
            .arg("-data")
            .arg(state.path().join("workspace"))
            .arg("-configuration")
            .arg(state.path().join("configuration"))
            .arg("--jvm-arg=-Xms128m")
            .env_remove("CLIENT_PORT")
            .env_remove("CLIENT_HOST");
    }
    if kind == ServerKind::Rust {
        process.env("RUSTUP_AUTO_INSTALL", "0");
    }
    #[cfg(windows)]
    process.creation_flags(0x0800_0000);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("start the server"),
    };
    let mut stdin = child.stdin.take().context("open the server's stdin")?;
    let stdout = child.stdout.take().context("open the server's stdout")?;
    let (output, mut messages) = mpsc::channel(4);
    // A separate reader preserves the frame even when a command interrupts the server loop.
    let reader = nexus_task::spawn(async move {
        let mut stdout = BufReader::new(stdout);
        loop {
            match read_frame(&mut stdout).await {
                Ok(Some(message)) => {
                    if output.send(Ok(message)).await.is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    drop(output.send(Err(error)).await);
                    break;
                }
            }
        }
    });

    let root_uri = Url::from_directory_path(root).map_err(|_| anyhow::anyhow!("invalid workspace folder"))?;
    let folder = json!({
        "uri": root_uri.as_str(),
        "name": root.file_name().and_then(|name| name.to_str()).unwrap_or("Project"),
    });
    let startup = if kind == ServerKind::Java {
        JAVA_STARTUP
    } else {
        STARTUP
    };
    let initialized = timeout(startup, initialize(kind, &root_uri, &folder, &mut stdin, &mut messages))
        .await
        .context("initialize timed out")??;
    let mut session = Session {
        folder,
        settings: settings(kind),
        capabilities: initialized.into(),
        documents: HashMap::new(),
        pending: HashMap::new(),
        diagnostic_due: HashMap::new(),
        next_request: 1,
    };
    let outcome = session.run(&mut stdin, &mut messages, &mut commands, valid).await;

    if outcome.is_ok() {
        // Even a hung server is reaped once the last tab goes away.
        let _shutdown = timeout(SHUTDOWN, session.shutdown(&mut stdin, &mut messages)).await;
        drop(stdin);
        let _wait = timeout(SHUTDOWN, child.wait()).await;
    }
    reader.abort();
    outcome
}

fn executable(program: &str, directories: &[PathBuf]) -> Option<PathBuf> {
    #[cfg(windows)]
    const SUFFIXES: &[&str] = &[".exe", ".cmd", ".bat"];
    #[cfg(not(windows))]
    const SUFFIXES: &[&str] = &[""];
    directories
        .iter()
        .flat_map(|directory| {
            SUFFIXES
                .iter()
                .map(move |suffix| directory.join(format!("{program}{suffix}")))
        })
        .find(|candidate| {
            candidate.metadata().is_ok_and(|metadata| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                metadata.is_file()
            })
        })
}

fn settings(kind: ServerKind) -> Value {
    match kind {
        // Completion and navigation use source analysis without executing the project's build scripts or macros.
        ServerKind::Rust => json!({
            "cargo": { "buildScripts": { "enable": false } },
            "procMacro": { "enable": false },
            "checkOnSave": false,
        }),
        _ => json!({}),
    }
}

async fn initialize(
    kind: ServerKind,
    root_uri: &Url,
    folder: &Value,
    stdin: &mut ChildStdin,
    messages: &mut mpsc::Receiver<Result<Value>>,
) -> Result<InitializeResult> {
    let settings = settings(kind);
    write_frame(
        stdin,
        &request(0, "initialize", json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "Nexus", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": root_uri.as_str(),
            "workspaceFolders": [folder],
            "initializationOptions": settings,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true,
                    "diagnostics": { "refreshSupport": true },
                },
                "textDocument": {
                    "publishDiagnostics": { "versionSupport": true },
                    "diagnostic": { "dynamicRegistration": false },
                    "completion": {
                        "completionItem": { "snippetSupport": true, "documentationFormat": ["markdown", "plaintext"] },
                        "contextSupport": true,
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "definition": { "linkSupport": true },
                    "formatting": { "dynamicRegistration": false },
                },
            },
        })),
    ).await?;
    loop {
        let message = messages.recv().await.context("server closed during initialization")??;
        if message["id"] == 0 && message.get("method").is_none() {
            if let Some(error) = message.get("error") {
                bail!(
                    "initialize failed: {}",
                    error["message"].as_str().unwrap_or("server error")
                );
            }
            let initialized: InitializeResult = serde_json::from_value(message["result"].clone())?;
            ensure!(
                initialized
                    .capabilities
                    .position_encoding
                    .as_ref()
                    .is_none_or(|encoding| encoding == &PositionEncodingKind::UTF16),
                "the server did not select UTF-16 positions",
            );
            write_frame(stdin, &notification("initialized", json!({}))).await?;
            return Ok(initialized);
        }
        if let Some(reply) = server_request(&message, folder, &settings) {
            write_frame(stdin, &reply).await?;
        }
    }
}

struct Capabilities {
    sync: TextDocumentSyncKind,
    open_close: bool,
    save: Option<bool>,
    completion: bool,
    hover: bool,
    definition: bool,
    formatting: bool,
    diagnostics: Option<DiagnosticOptions>,
}

impl From<InitializeResult> for Capabilities {
    fn from(result: InitializeResult) -> Self {
        use lsp_types::{HoverProviderCapability, OneOf};
        let caps = result.capabilities;
        let (sync, open_close, save) = match caps.text_document_sync {
            Some(TextDocumentSyncCapability::Kind(kind)) => (kind, kind != TextDocumentSyncKind::NONE, None),
            Some(TextDocumentSyncCapability::Options(options)) => (
                options.change.unwrap_or(TextDocumentSyncKind::NONE),
                options.open_close.unwrap_or(false),
                match options.save {
                    Some(TextDocumentSyncSaveOptions::Supported(true)) => Some(false),
                    Some(TextDocumentSyncSaveOptions::SaveOptions(save)) => Some(save.include_text.unwrap_or(false)),
                    _ => None,
                },
            ),
            None => (TextDocumentSyncKind::NONE, false, None),
        };
        Self {
            sync,
            open_close,
            save,
            completion: caps.completion_provider.is_some(),
            hover: caps
                .hover_provider
                .is_some_and(|value| !matches!(value, HoverProviderCapability::Simple(false))),
            definition: caps
                .definition_provider
                .is_some_and(|value| !matches!(value, OneOf::Left(false))),
            formatting: caps
                .document_formatting_provider
                .is_some_and(|value| !matches!(value, OneOf::Left(false))),
            diagnostics: caps.diagnostic_provider.map(|provider| match provider {
                DiagnosticServerCapabilities::Options(options) => options,
                DiagnosticServerCapabilities::RegistrationOptions(options) => options.diagnostic_options,
            }),
        }
    }
}

enum Reply {
    Editor(oneshot::Sender<QueryResult>),
    Diagnostics,
}

struct Pending {
    document: u64,
    version: i32,
    deadline: Instant,
    reply: Reply,
}

struct Session {
    folder: Value,
    settings: Value,
    capabilities: Capabilities,
    documents: HashMap<u64, OpenFile>,
    pending: HashMap<u64, Pending>,
    diagnostic_due: HashMap<u64, Instant>,
    next_request: u64,
}

impl Session {
    async fn run(
        &mut self,
        stdin: &mut ChildStdin,
        messages: &mut mpsc::Receiver<Result<Value>>,
        commands: &mut mpsc::UnboundedReceiver<Command>,
        valid: Guard,
    ) -> Result<()> {
        let mut reap = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command.filter(|_| valid()) else { return Ok(()); };
                    if let Some(message) = self.command(command) {
                        write_frame(stdin, &message).await?;
                    }
                }
                message = messages.recv() => {
                    let Some(message) = message else { return Ok(()); };
                    if !valid() { return Ok(()); }
                    if let Some(reply) = self.message(message?) {
                        write_frame(stdin, &reply).await?;
                    }
                }
                _ = reap.tick(), if !self.pending.is_empty() || !self.diagnostic_due.is_empty() => {
                    for id in self.expire() {
                        write_frame(stdin, &notification("$/cancelRequest", json!({"id": id}))).await?;
                    }
                    for request in self.ready_diagnostics() {
                        write_frame(stdin, &request).await?;
                    }
                }
            }
        }
    }

    fn command(&mut self, command: Command) -> Option<Value> {
        match command {
            Command::Open { id, file } => {
                let message = self.capabilities.open_close.then(|| {
                    notification(
                        "textDocument/didOpen",
                        json!({
                            "textDocument": {
                                "uri": file.uri.as_str(),
                                "languageId": file.language,
                                "version": file.version,
                                "text": file.text.to_string(),
                            },
                        }),
                    )
                });
                self.documents.insert(id, file);
                self.schedule_diagnostics(id);
                message
            }
            Command::Change {
                id,
                version,
                text: new_text,
            } => {
                let file = self.documents.get_mut(&id)?;
                if version <= file.version {
                    return None;
                }
                let change = match self.capabilities.sync {
                    TextDocumentSyncKind::INCREMENTAL => Some(text::incremental_change(&file.text, &new_text)),
                    TextDocumentSyncKind::FULL => Some(TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: new_text.to_string(),
                    }),
                    _ => None,
                };
                file.version = version;
                file.text = new_text;
                let message = change.map(|change| {
                    notification(
                        "textDocument/didChange",
                        json!({
                            "textDocument": {"uri": file.uri.as_str(), "version": version},
                            "contentChanges": [change],
                        }),
                    )
                });
                self.schedule_diagnostics(id);
                message
            }
            Command::Save { id, saved } => {
                self.schedule_diagnostics(id);
                let file = self.documents.get(&id)?;
                let include_text = self.capabilities.save?;
                let mut params = json!({"textDocument": {"uri": file.uri.as_str()}});
                if include_text {
                    params["text"] = json!(saved.as_ref());
                }
                Some(notification("textDocument/didSave", params))
            }
            Command::Close(id) => {
                self.diagnostic_due.remove(&id);
                let file = self.documents.remove(&id)?;
                self.schedule_diagnostics(id);
                self.capabilities.open_close.then(|| {
                    notification(
                        "textDocument/didClose",
                        json!({
                            "textDocument": {"uri": file.uri.as_str()},
                        }),
                    )
                })
            }
            Command::Query {
                id,
                version,
                feature,
                offset,
                reply,
            } => {
                if reply.is_closed() {
                    return None;
                }
                let Some(file) = self.documents.get(&id).filter(|file| file.version == version) else {
                    drop(reply.send(Err(QueryError::Stale)));
                    return None;
                };
                if self.capabilities.sync == TextDocumentSyncKind::NONE {
                    drop(reply.send(Err(QueryError::Unsupported)));
                    return None;
                }
                let mut params = json!({"textDocument": {"uri": file.uri.as_str()}});
                let mut deadline = QUERY;
                if !matches!(feature, Feature::Format(_)) {
                    params["position"] = json!(text::server_position(&file.text, offset));
                }
                let method = match feature {
                    Feature::Completion(context) if self.capabilities.completion => {
                        params["context"] = json!(context);
                        "textDocument/completion"
                    }
                    Feature::Hover if self.capabilities.hover => "textDocument/hover",
                    Feature::Definition if self.capabilities.definition => "textDocument/definition",
                    Feature::Format(options) if self.capabilities.formatting => {
                        params["options"] = json!(options);
                        deadline = FORMAT_QUERY;
                        "textDocument/formatting"
                    }
                    _ => {
                        drop(reply.send(Err(QueryError::Unsupported)));
                        return None;
                    }
                };
                Some(self.start_request(
                    Pending {
                        document: id,
                        version,
                        deadline: Instant::now() + deadline,
                        reply: Reply::Editor(reply),
                    },
                    method,
                    params,
                ))
            }
        }
    }

    fn start_request(&mut self, pending: Pending, method: &str, params: Value) -> Value {
        let id = self.next_request;
        self.next_request += 1;
        self.pending.insert(id, pending);
        request(id, method, params)
    }

    fn schedule_diagnostics(&mut self, id: u64) {
        if let Some(options) = &self.capabilities.diagnostics {
            let at = Instant::now() + DIAGNOSTIC_DELAY;
            if options.inter_file_dependencies {
                self.diagnostic_due.extend(self.documents.keys().map(|&id| (id, at)));
            } else if self.documents.contains_key(&id) {
                self.diagnostic_due.insert(id, at);
            }
        }
    }

    fn ready_diagnostics(&mut self) -> Vec<Value> {
        let Some(options) = &self.capabilities.diagnostics else {
            return Vec::new();
        };
        let identifier = options.identifier.clone();
        let now = Instant::now();
        let ready = self
            .diagnostic_due
            .extract_if(|id, at| {
                *at <= now
                    && !self
                        .pending
                        .values()
                        .any(|request| request.document == *id && matches!(request.reply, Reply::Diagnostics))
            })
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        ready
            .into_iter()
            .filter_map(|id| {
                let file = self.documents.get(&id)?;
                let mut params = json!({"textDocument": {"uri": file.uri.as_str()}});
                if let Some(identifier) = &identifier {
                    params["identifier"] = json!(identifier);
                }
                let pending = Pending {
                    document: id,
                    version: file.version,
                    deadline: now + DIAGNOSTIC_QUERY,
                    reply: Reply::Diagnostics,
                };
                Some(self.start_request(pending, "textDocument/diagnostic", params))
            })
            .collect()
    }

    fn message(&mut self, mut message: Value) -> Option<Value> {
        if message.get("method").is_some() {
            if message["method"] == "textDocument/publishDiagnostics"
                && let Ok(report) = serde_json::from_value(message["params"].take())
            {
                self.publish(report);
            }
            if message["method"] == "workspace/diagnostic/refresh" && self.capabilities.diagnostics.is_some() {
                let at = Instant::now() + DIAGNOSTIC_DELAY;
                self.diagnostic_due.extend(self.documents.keys().map(|&id| (id, at)));
            }
            return server_request(&message, &self.folder, &self.settings);
        }
        let id = message["id"].as_u64()?;
        let pending = self.pending.remove(&id)?;
        let file = self
            .documents
            .get(&pending.document)
            .filter(|file| file.version == pending.version);
        match pending.reply {
            Reply::Editor(reply) => {
                let result = if file.is_none() {
                    Err(QueryError::Stale)
                } else if let Some(error) = message.get("error") {
                    let message = error["message"]
                        .as_str()
                        .unwrap_or("The language server returned an error.");
                    Err(QueryError::Rejected(
                        message.lines().next().unwrap_or_default().chars().take(240).collect(),
                    ))
                } else {
                    message
                        .as_object_mut()
                        .and_then(|response| response.remove("result"))
                        .ok_or_else(|| QueryError::Rejected("The language server returned an invalid response.".into()))
                };
                drop(reply.send(result));
            }
            Reply::Diagnostics => {
                if let Some(file) = file
                    && let Ok(DocumentDiagnosticReport::Full(report)) = serde_json::from_value(message["result"].take())
                {
                    deliver_diagnostics(file, report.full_document_diagnostic_report.items);
                }
            }
        }
        None
    }

    fn publish(&self, report: PublishDiagnosticsParams) {
        let Some(file) = self
            .documents
            .values()
            .find(|file| file.uri.as_str() == report.uri.as_str())
        else {
            return;
        };
        if report.version.is_some_and(|version| version != file.version)
            || self.capabilities.sync == TextDocumentSyncKind::NONE
        {
            return;
        }
        deliver_diagnostics(file, report.diagnostics);
    }

    fn expire(&mut self) -> Vec<u64> {
        let now = Instant::now();
        self.pending
            .extract_if(|_, request| {
                request.deadline <= now
                    || matches!(&request.reply, Reply::Editor(reply) if reply.is_closed())
                    || !self
                        .documents
                        .get(&request.document)
                        .is_some_and(|file| file.version == request.version)
            })
            .map(|(id, request)| {
                if let Reply::Editor(reply) = request.reply {
                    let error = if request.deadline <= now {
                        QueryError::TimedOut
                    } else {
                        QueryError::Stale
                    };
                    drop(reply.send(Err(error)));
                }
                id
            })
            .collect()
    }

    async fn shutdown(&self, stdin: &mut ChildStdin, messages: &mut mpsc::Receiver<Result<Value>>) -> Result<()> {
        let id = self.next_request;
        write_frame(stdin, &request(id, "shutdown", Value::Null)).await?;
        while let Some(message) = messages.recv().await {
            let message = message?;
            if message["id"] == id && message.get("method").is_none() {
                write_frame(stdin, &notification("exit", Value::Null)).await?;
                break;
            }
        }
        Ok(())
    }
}

fn deliver_diagnostics(file: &OpenFile, diagnostics: Vec<Diagnostic>) {
    let mut diagnostics = diagnostics
        .into_iter()
        .filter_map(|mut diagnostic| {
            diagnostic.range = text::editor_range(&file.text, diagnostic.range)?;
            Some(diagnostic)
        })
        .collect::<Vec<_>>();
    // GPUI's diagnostics tree seeks through entries ordered by start offset.
    diagnostics.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.range.end));
    drop(file.updates.send(DiagnosticBatch {
        version: file.version,
        diagnostics,
    }));
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn notification(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

fn server_request(message: &Value, folder: &Value, settings: &Value) -> Option<Value> {
    let id = message.get("id")?;
    let result = match message["method"].as_str()? {
        "workspace/workspaceFolders" => json!([folder]),
        "workspace/configuration" => Value::Array(
            message["params"]["items"]
                .as_array()?
                .iter()
                .map(|item| match item["section"].as_str() {
                    Some("rust-analyzer" | "") | None => settings.clone(),
                    Some(_) => Value::Null,
                })
                .collect(),
        ),
        "workspace/applyEdit" => json!({"applied": false}),
        "workspace/diagnostic/refresh" => Value::Null,
        _ => {
            return Some(json!({
                "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not supported" },
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub(super) async fn read_frame(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<Value>> {
    let mut header = String::new();
    let mut length = None;
    let mut remaining = MAX_HEADER;
    loop {
        header.clear();
        let count = (&mut *reader)
            .take((remaining + 1) as u64)
            .read_line(&mut header)
            .await?;
        if count == 0 && remaining == MAX_HEADER {
            return Ok(None);
        }
        ensure!(count > 0 && count <= remaining, "invalid language server headers");
        remaining -= count;
        if header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').context("invalid language server header")?;
        if name.eq_ignore_ascii_case("Content-Length") {
            ensure!(length.is_none(), "duplicate Content-Length header");
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let length = length.context("missing Content-Length header")?;
    ensure!(
        (1..=MAX_MESSAGE).contains(&length),
        "invalid language server message length"
    );
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    Ok(Some(serde_json::from_slice(&body)?))
}

pub(super) async fn write_frame(writer: &mut (impl AsyncWrite + Unpin), message: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(message)?;
    let header = format!("Content-Length: {}\r\n\r\n", bytes.len());
    timeout(IO, async {
        writer.write_all(header.as_bytes()).await?;
        writer.write_all(&bytes).await?;
        writer.flush().await
    })
    .await
    .context("language server write timed out")??;
    Ok(())
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
