//! Local language servers for a Files workspace. A tab holds one open document.
mod config;
pub(super) mod formatting;
mod protocol;
pub(super) mod text;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use gpui_kit::component::input::Rope;
use lsp_types::{CompletionContext, Diagnostic, FormattingOptions};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use url::Url;

use super::file_lifetime::Guard;
use config::{ServerKind, language, project};

type Project = (PathBuf, ServerKind);
struct Pool {
    servers: Mutex<HashMap<Project, Weak<Server>>>,
    valid: Guard,
}

#[derive(Clone)]
pub(super) struct Servers(Arc<Pool>);

impl Servers {
    pub(super) fn new(valid: Guard) -> Self {
        Self(Arc::new(Pool {
            servers: Mutex::default(),
            valid,
        }))
    }

    /// Discover the installed program and workspace off the UI thread.
    pub(super) fn connection(&self, scope: &Path, file: &Path, valid: Guard) -> Option<Connection> {
        let (kind, language) = language(file)?;
        if !valid() {
            return None;
        }
        let scope = scope.canonicalize().ok()?;
        if !file.starts_with(&scope) {
            return None;
        }
        let root = project(kind, &scope, file)?;
        let uri = Url::from_file_path(file).ok()?;
        let key = (root.clone(), kind);
        let mut pool = self.0.servers.lock().ok()?;
        pool.retain(|_, server| server.strong_count() > 0);
        if let Some(server) = pool.get(&key).and_then(Weak::upgrade)
            && !server.send.is_closed()
        {
            return Some(Connection { server, uri, language });
        }
        if !valid() {
            return None;
        }
        let server = match Server::start(kind, root, self.0.valid.clone()) {
            Ok(server) => server,
            Err(error) => {
                eprintln!("{}: {error}", kind.program());
                return None;
            }
        };
        pool.insert(key, Arc::downgrade(&server));
        Some(Connection { server, uri, language })
    }
}

struct Server {
    send: mpsc::UnboundedSender<Command>,
    version: AtomicI32,
}

impl Server {
    // Reopening a URI on this process must not reuse a version from the earlier buffer.
    fn next_version(&self) -> i32 {
        self.version.fetch_add(1, Ordering::Relaxed)
    }

    fn start(kind: ServerKind, root: PathBuf, valid: Guard) -> std::io::Result<Arc<Self>> {
        let (send, receive) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name(format!("language-server-{}", kind.program()))
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|runtime| runtime.block_on(protocol::run(kind, &root, receive, valid)));
                if let Err(error) = result {
                    eprintln!("{}: {error:#}", kind.program());
                }
            })?;
        Ok(Arc::new(Self {
            send,
            version: AtomicI32::new(1),
        }))
    }
}

pub(super) struct Connection {
    server: Arc<Server>,
    uri: Url,
    language: &'static str,
}

impl Connection {
    pub(super) fn open(self, text: Rope) -> (Document, mpsc::UnboundedReceiver<DiagnosticBatch>) {
        let version = self.server.next_version();
        let id = version as u64;
        let (updates, received) = mpsc::unbounded_channel();
        let uri = self.uri;
        drop(self.server.send.send(Command::Open {
            id,
            file: OpenFile {
                uri: uri.clone(),
                language: self.language,
                text,
                version,
                updates,
            },
        }));
        let document = Document(Arc::new(DocumentInner {
            id,
            server: self.server,
            uri,
            version: AtomicI32::new(version),
        }));
        (document, received)
    }
}

#[derive(Clone)]
pub(super) struct Document(Arc<DocumentInner>);

struct DocumentInner {
    id: u64,
    server: Arc<Server>,
    uri: Url,
    // Zero is the closed state. Edits and requests originate on the UI thread.
    version: AtomicI32,
}

impl Drop for DocumentInner {
    fn drop(&mut self) {
        self.close();
    }
}

impl DocumentInner {
    fn close(&self) {
        if self.version.swap(0, Ordering::AcqRel) != 0 {
            drop(self.server.send.send(Command::Close(self.id)));
        }
    }
}

impl Document {
    pub(super) fn uri(&self) -> &Url {
        &self.0.uri
    }

    pub(super) fn version(&self) -> i32 {
        self.0.version.load(Ordering::Acquire)
    }

    pub(super) fn connected(&self) -> bool {
        self.version() != 0 && !self.0.server.send.is_closed()
    }

    pub(super) fn change(&self, text: Rope) {
        let version = self.0.server.next_version();
        if self
            .0
            .version
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current != 0).then_some(version)
            })
            .is_err()
        {
            return;
        }
        drop(self.0.server.send.send(Command::Change {
            id: self.0.id,
            version,
            text,
        }));
    }

    pub(super) fn save(&self, saved: gpui_kit::SharedString) {
        drop(self.0.server.send.send(Command::Save { id: self.0.id, saved }));
    }

    pub(super) fn close(&self) {
        self.0.close();
    }

    pub(super) fn query(
        &self,
        version: i32,
        feature: Feature,
        offset: usize,
    ) -> Option<oneshot::Receiver<QueryResult>> {
        if version == 0 {
            return None;
        }
        let (reply, response) = oneshot::channel();
        self.0
            .server
            .send
            .send(Command::Query {
                id: self.0.id,
                version,
                feature,
                offset,
                reply,
            })
            .ok()?;
        Some(response)
    }
}

pub(super) enum Feature {
    Completion(CompletionContext),
    Hover,
    Definition,
    Format(FormattingOptions),
}

pub(super) type QueryResult = Result<Value, QueryError>;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum QueryError {
    Unsupported,
    Stale,
    TimedOut,
    Rejected(String),
}

struct OpenFile {
    uri: Url,
    language: &'static str,
    text: Rope,
    version: i32,
    updates: mpsc::UnboundedSender<DiagnosticBatch>,
}

pub(super) struct DiagnosticBatch {
    pub(super) version: i32,
    pub(super) diagnostics: Vec<Diagnostic>,
}

enum Command {
    Open {
        id: u64,
        file: OpenFile,
    },
    Change {
        id: u64,
        version: i32,
        text: Rope,
    },
    Save {
        id: u64,
        saved: gpui_kit::SharedString,
    },
    Close(u64),
    Query {
        id: u64,
        version: i32,
        feature: Feature,
        offset: usize,
        reply: oneshot::Sender<QueryResult>,
    },
}

#[cfg(test)]
mod tests;
