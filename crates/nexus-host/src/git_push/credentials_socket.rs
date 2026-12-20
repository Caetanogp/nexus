use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::task::{JoinHandle, JoinSet};

use crate::files::Paths;
use crate::secrets::{HistorySecrets, MIN_SECRET_CHARS};

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_TOKEN_BYTES: u64 = 16 * 1024;
const MAX_CONNECTIONS: usize = 8;

fn socket(paths: &Paths) -> PathBuf {
    paths.run().join("git.sock")
}

pub(crate) struct CredentialRecorder {
    socket: PathBuf,
    task: JoinHandle<()>,
}

impl CredentialRecorder {
    /// The host holds its lock and has made the run directory private before binding.
    pub(crate) fn start(paths: &Paths, secrets: HistorySecrets) -> io::Result<Self> {
        let socket = socket(paths);
        match std::fs::remove_file(&socket) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&socket)?;
        if let Err(error) = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)) {
            let _ = std::fs::remove_file(&socket);
            return Err(error);
        }
        let task = nexus_task::spawn(async move {
            let capacity = Arc::new(Semaphore::new(MAX_CONNECTIONS));
            let warned = Arc::new(Once::new());
            let mut connections = JoinSet::new();
            while let Ok(permit) = capacity.clone().acquire_owned().await {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                while connections.try_join_next().is_some() {}
                let (secrets, warned) = (secrets.clone(), warned.clone());
                connections.spawn(async move {
                    let _permit = permit;
                    let _ = tokio::time::timeout(TIMEOUT, learn(stream, &secrets, &warned)).await;
                });
            }
        });
        Ok(Self { socket, task })
    }
}

impl Drop for CredentialRecorder {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.socket);
    }
}

async fn learn(mut stream: UnixStream, secrets: &HistorySecrets, warned: &Once) -> io::Result<()> {
    let mut token = String::new();
    (&mut stream)
        .take(MAX_TOKEN_BYTES + 1)
        .read_to_string(&mut token)
        .await?;
    if token.len() as u64 <= MAX_TOKEN_BYTES
        && token.chars().take(MIN_SECRET_CHARS).count() == MIN_SECRET_CHARS
        && super::usable(&token)
    {
        if secrets.remember_socket_token(&token) {
            stream.write_all(&[1]).await?;
        } else {
            warned.call_once(|| eprintln!("nexus-host: GitHub credential registration reached its memory limit."));
        }
    }
    Ok(())
}

/// Git must receive the token only after the serving host confirms it learned the value.
pub(super) async fn record(paths: &Paths, token: &str) -> io::Result<()> {
    tokio::time::timeout(TIMEOUT, async {
        let mut stream = UnixStream::connect(socket(paths)).await?;
        stream.write_all(token.as_bytes()).await?;
        stream.shutdown().await?;
        if stream.read_u8().await? == 1 {
            Ok(())
        } else {
            Err(io::ErrorKind::InvalidData.into())
        }
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_idle_connection_leaves_room_for_another_helper() {
        let folder = tempfile::tempdir().expect("host folder");
        let paths = Paths::at(folder.path().to_path_buf());
        paths.create().expect("private run folder");
        let secrets = HistorySecrets::default();
        let _recorder = CredentialRecorder::start(&paths, secrets.clone()).expect("recorder");
        let _idle = UnixStream::connect(socket(&paths)).await.expect("idle connection");

        tokio::time::timeout(Duration::from_secs(1), record(&paths, "fake-concurrent-token"))
            .await
            .expect("helper finishes before the idle connection times out")
            .expect("registration");
        assert!(secrets.hides("fake-concurrent-token"));
    }
}
