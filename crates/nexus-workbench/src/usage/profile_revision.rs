use std::fs::{self, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::cache::open_regular;
use crate::event::SessionAgent;

pub(super) type Revision = [u8; 32];

pub(super) fn profile_revision(
    agent: SessionAgent,
    program: &Path,
    profile: &Path,
    claude_state: Option<&Path>,
) -> Option<Revision> {
    let mut digest = Sha256::new();
    let program = program.canonicalize().ok()?;
    update_path(&mut digest, &program);
    update_file(&mut digest, &program)?;

    let profile = match profile.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => profile.to_path_buf(),
        Err(_) => return None,
    };
    update_path(&mut digest, &profile);
    match fs::metadata(&profile) {
        // Directory identity is stable when the agent writes unrelated cached data.
        Ok(metadata) if metadata.is_dir() => update_identity(&mut digest, &metadata),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        _ => return None,
    }
    let files: &[&str] = match agent {
        SessionAgent::Claude => &[".credentials.json"],
        SessionAgent::Codex => &["auth.json", "config.toml"],
        SessionAgent::Antigravity => &["oauth_creds.json", "google_accounts.json", "settings.json"],
        #[cfg(feature = "grok")]
        SessionAgent::Grok => &["auth.json"],
        _ => &[],
    };
    for file in files {
        // Read metadata only. Credential contents never enter the usage process.
        update_file(&mut digest, &profile.join(file))?;
    }
    if let Some(state) = claude_state {
        update_claude_identity(&mut digest, state)?;
    }
    Some(digest.finalize().into())
}

fn update_path(digest: &mut Sha256, path: &Path) {
    digest.update(path.as_os_str().as_encoded_bytes());
    digest.update([0]);
}

fn update_file(digest: &mut Sha256, path: &Path) -> Option<()> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            digest.update([0]);
            return Some(());
        }
        _ => return None,
    };
    digest.update([1]);
    update_identity(digest, &metadata);
    digest.update(metadata.len().to_le_bytes());
    let modified = metadata.modified().ok()?;
    let modified = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    digest.update(modified.as_nanos().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        digest.update(metadata.ctime().to_le_bytes());
        digest.update(metadata.ctime_nsec().to_le_bytes());
    }
    Some(())
}

fn update_identity(digest: &mut Sha256, metadata: &Metadata) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        digest.update(metadata.dev().to_le_bytes());
        digest.update(metadata.ino().to_le_bytes());
    }
    #[cfg(not(unix))]
    if let Ok(created) = metadata.created()
        && let Ok(created) = created.duration_since(std::time::UNIX_EPOCH)
    {
        digest.update(created.as_nanos().to_le_bytes());
    }
}

fn update_claude_identity(digest: &mut Sha256, path: &Path) -> Option<()> {
    const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
    // Claude keeps public account attributes in its settings state, separate from credentials.
    // Hash only those attributes. Quota and project state can change on every read.
    let state: Value = match open_regular(path, OpenOptions::new().read(true)) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(MAX_STATE_BYTES + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() as u64 > MAX_STATE_BYTES {
                return None;
            }
            serde_json::from_slice(&bytes).ok()?
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Value::Null,
        Err(_) => return None,
    };
    let account = &state["oauthAccount"];
    let identity = account["accountUuid"]
        .as_str()
        .or_else(|| account["emailAddress"].as_str());
    for value in [identity, account["organizationUuid"].as_str()] {
        if let Some(value) = value {
            digest.update(value.as_bytes());
        }
        digest.update([0]);
    }
    Some(())
}
