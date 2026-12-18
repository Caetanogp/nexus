//! Cloud machines run Linux. On other systems the host has no Unix socket for git's helper to register a token with,
//! and no `gh` wrapper: these stand in for `credentials_socket` and `gh`, and each one fails.

use std::io;
use std::path::Path;

use crate::files::Paths;
use crate::secrets::HistorySecrets;

/// Never started: see the module's note.
pub(crate) struct CredentialRecorder;

impl CredentialRecorder {
    pub(crate) fn start(_paths: &Paths, _secrets: HistorySecrets) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "GitHub credential registration needs a Unix socket",
        ))
    }
}

pub(super) async fn record(_paths: &Paths, _token: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn install(_paths: &Paths, _home: &Path) -> Result<(), String> {
    Err("The GitHub CLI wrapper is for Linux and macOS".into())
}
