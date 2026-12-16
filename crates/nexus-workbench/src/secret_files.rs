//! A secret's file, as `request_secret` delivers it: 0600 in a 0700 folder per session, a random name, the agent told
//! only its path. The desktop apps write it on their own computer; `nexus-host` writes it on a person's own server from
//! the value the app hands back in its answer (`app_relay`), so the agent there reads it.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::app_tools::SECRET_TTL;

/// The field of a relayed `request_secret` answer that carries the person's value to a server's host, which writes it
/// and puts the file's path in its place ([`take_value`]). Only an app connected over SSH sends it.
pub const VALUE_FIELD: &str = "nexusSecret";

/// The secret's name and value in a relayed answer, taken out of it. None: the answer carries none.
pub fn take_value(reply: &mut Value) -> Option<(String, String)> {
    let carried = reply.as_object_mut()?.remove(VALUE_FIELD)?;
    let name = carried["name"].as_str()?.to_string();
    let value = carried["value"].as_str()?.to_string();
    Some((name, value))
}

/// The answer the agent gets once the file is written: `reply` with its text naming the file.
pub fn provided(reply: &Value, name: &str, path: &Path) -> Value {
    serde_json::json!({"jsonrpc": "2.0", "id": reply["id"],
        "result": {"content": [{"type": "text", "text": provided_text(name, path)}], "isError": false}})
}

/// A folder that only this user can enter: made with mode 0700, or set to it. Refuses a link in its place.
fn private_dir(dir: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", dir.display());
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).map_err(failed)?;
    let meta = std::fs::symlink_metadata(dir).map_err(failed)?;
    if !is_plain_dir(&meta) {
        return Err(format!("{} is not a folder.", dir.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(failed)?;
    }
    Ok(())
}

fn is_plain_dir(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir()
}

/// The session's folder under `base`: the session id, with any character but a letter, a digit or `-` dropped.
pub fn session_dir(base: &Path, thread: &str) -> PathBuf {
    let name: String = thread
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(64)
        .collect();
    base.join(if name.is_empty() { "session".into() } else { name })
}

/// Makes the secrets base and the session's folder private before a write or a sandboxed launch. The error is the
/// cause, naming the folder: a link in its place is refused, never removed.
pub fn prepare_session_dir(base: &Path, thread: &str) -> Result<PathBuf, String> {
    private_dir(base)?;
    let dir = session_dir(base, thread);
    private_dir(&dir)?;
    Ok(dir)
}

/// Writes `value` to a new file with a random name, mode 0600, in the session's folder under `base`. The error says
/// what failed, never the value.
pub fn write(base: &Path, thread: &str, value: &str) -> Result<PathBuf, String> {
    write_with_cleanup(base, thread, value, remove)
}

/// Writes a host's secret file. A failed write can remove the empty session folder on the host.
pub fn write_for_host(base: &Path, thread: &str, value: &str) -> Result<PathBuf, String> {
    write_with_cleanup(base, thread, value, remove_from_host)
}

fn write_with_cleanup(base: &Path, thread: &str, value: &str, cleanup: fn(&Path)) -> Result<PathBuf, String> {
    let failed = |error: std::io::Error| format!("Nexus could not write the secret's file: {}", error.kind());
    let dir = prepare_session_dir(base, thread)
        .map_err(|cause| format!("Nexus could not make the session's secrets folder: {cause}"))?;
    let path = dir.join(uuid::Uuid::new_v4().simple().to_string());
    let mut options = std::fs::OpenOptions::new();
    // A new file only: never one that is there already, or a link.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path).map_err(failed)?;
    if let Err(error) = file.write_all(value.as_bytes()).and_then(|()| file.flush()) {
        drop(file);
        cleanup(&path);
        return Err(failed(error));
    }
    Ok(path)
}

/// Deletes a secret's file. A running sandbox can still have the session's folder mounted.
pub fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Deletes a host's secret file and its session folder, if empty.
pub fn remove_from_host(path: &Path) {
    remove(path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Deletes leftover files at app start. Keep the session folders mounted by the background service's agents.
#[cfg(unix)]
pub fn clear_files(base: &Path) {
    use nix::dir::Dir;
    use nix::fcntl::OFlag;
    use nix::sys::stat::Mode;
    use nix::unistd::{UnlinkatFlags, unlinkat};

    // Open each directory without following links. Use its descriptor even if its path changes during cleanup.
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let Ok(mut base) = Dir::open(base, flags, Mode::empty()) else {
        return;
    };
    let names = |dir: &mut Dir| {
        dir.iter()
            .flatten()
            .filter(|entry| !matches!(entry.file_name().to_bytes(), b"." | b".."))
            .map(|entry| entry.file_name().to_owned())
            .collect::<Vec<_>>()
    };
    for name in names(&mut base) {
        if let Ok(mut session) = Dir::openat(&base, name.as_c_str(), flags, Mode::empty()) {
            for file in names(&mut session) {
                let _ = unlinkat(&session, file.as_c_str(), UnlinkatFlags::NoRemoveDir);
            }
        }
    }
}

/// Deletes leftover secrets at app start, folders included: no sandbox mounts them here. `remove_dir_all` does not
/// follow a junction or a link.
#[cfg(not(unix))]
pub fn clear_files(base: &Path) {
    let _ = std::fs::remove_dir_all(base);
}

/// What the agent reads when the person provided the secret: the path and how to use it. Never the value.
pub fn provided_text(name: &str, path: &Path) -> String {
    let path = path.display();
    format!(
        "The person provided {name}. It is in the file {path}, readable only by this user. It is deleted when this \
         agent run ends, or {} minutes from now. Read it only inside a shell command, for example \
         `VALUE=\"$(cat '{path}')\" the-command`, or pass the path to a --from-file option. Never print it, echo it, \
         or copy it into files in the repository.",
        SECRET_TTL.as_secs() / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_file_keeps_the_session_folder() {
        let temp = tempfile::tempdir().expect("temp dir");
        let file = write(temp.path(), "session", "test words").expect("secret file");
        remove(&file);
        assert!(!file.exists());
        assert!(session_dir(temp.path(), "session").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn preparing_a_session_refuses_links() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("temp dir");
        let base = temp.path().join("secrets");
        std::fs::create_dir(&base).expect("secrets folder");
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).expect("outside folder");
        symlink(&outside, session_dir(&base, "session")).expect("session link");
        let error = prepare_session_dir(&base, "session").expect_err("a linked session folder");
        assert!(error.ends_with("is not a folder."), "the cause stays: {error}");
        assert!(session_dir(&base, "session").is_symlink(), "the link is not removed");
        let linked_base = temp.path().join("linked-base");
        symlink(&outside, &linked_base).expect("base link");
        assert!(prepare_session_dir(&linked_base, "session").is_err());
    }
}
