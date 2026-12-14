//! A cloud session's files, as Gateway keeps them: the files its agents saved in the machine's outputs folder
//! (`~/outputs`), which the machine copies to Nexus's storage as they appear. The apps list and download them through
//! Gateway whether the machine is awake, asleep or gone, and reading them never wakes it.
//!
//! - `GET /v1/cloud/sessions/{session}/files`: the session's files, newest first. `enabled: false` when this Gateway
//!   keeps no files.
//! - `GET /v1/cloud/sessions/{session}/files/{file}`: the file again, with a short-lived link that downloads it
//!   straight from the storage.

use serde_json::Value;

use super::gateway::{GatewayCloud, checked, error};
use crate::{Error, Result};

/// One file of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFile {
    pub id: String,
    /// Its path in the outputs folder, with `/` between folders.
    pub path: String,
    pub size: u64,
    pub content_type: String,
    /// When Nexus got it, unix ms; 0 when Gateway did not say.
    pub created_at: i64,
}

impl SessionFile {
    /// The name the person sees: the path's last part.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    fn from_json(value: &Value) -> Option<SessionFile> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        let path = text("path").filter(|path| !path.is_empty())?;
        Some(SessionFile {
            id: text("id").filter(|id| super::gateway::valid_machine_id(id))?,
            path,
            size: value.get("size").and_then(Value::as_u64).unwrap_or_default(),
            content_type: text("contentType").unwrap_or_else(|| "application/octet-stream".into()),
            created_at: text("createdAt")
                .and_then(|at| super::parse_time(&at))
                .unwrap_or_default(),
        })
    }
}

/// A session's files, as Gateway answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFiles {
    /// This Gateway keeps agents' files.
    pub enabled: bool,
    /// Newest first.
    pub files: Vec<SessionFile>,
}

impl SessionFiles {
    /// Gateway's answer, read leniently: a missing `enabled` counts as on, and a file without an id or a path is
    /// skipped.
    pub fn from_json(value: &Value) -> SessionFiles {
        let mut files: Vec<SessionFile> = value
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(SessionFile::from_json)
            .collect();
        files.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.path.cmp(&b.path)));
        SessionFiles {
            enabled: value.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            files,
        }
    }
}

/// The size as people read it: `512 B`, `52 KB`, `1.4 MB`, `1.1 GB`.
pub fn size_words(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.;
    let mut unit = 0;
    while value >= 1000. && unit + 1 < UNITS.len() {
        value /= 1000.;
        unit += 1;
    }
    if value < 10. {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

impl GatewayCloud {
    /// Session `session`'s files. A 404 (a Gateway without agent files yet) reads as off.
    pub async fn files(&self, session: &str) -> Result<SessionFiles> {
        let session = checked(session)?;
        match self
            .client
            .get(&format!("/v1/cloud/sessions/{session}/files"))
            .await
            .map_err(error)
        {
            Ok(answer) => Ok(SessionFiles::from_json(&answer)),
            Err(Error::NotFound) => Ok(SessionFiles::default()),
            Err(error) => Err(error),
        }
    }

    /// A link that downloads file `file` of session `session`. It works for a few minutes, so it is asked for at
    /// each download.
    pub async fn file_link(&self, session: &str, file: &str) -> Result<String> {
        let (session, file) = (checked(session)?, checked(file)?);
        let answer = match self
            .client
            .get(&format!("/v1/cloud/sessions/{session}/files/{file}"))
            .await
            .map_err(error)
        {
            Ok(answer) => answer,
            Err(Error::NotFound) => return Err(Error::Other("Nexus no longer has this file.".into())),
            Err(error) => return Err(error),
        };
        answer
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string)
            .ok_or_else(|| Error::Other("Nexus answered no link.".into()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn files_read_leniently_newest_first() {
        let files = SessionFiles::from_json(&json!({
            "sessionId": "t_a",
            "files": [
                { "id": "fil_1", "path": "notes.md", "size": 12, "contentType": "text/markdown",
                  "createdAt": "2026-11-30T10:00:00Z" },
                { "id": "fil_2", "path": "paper/paper.pdf", "size": 52000, "contentType": "application/pdf",
                  "createdAt": "2026-11-30T12:00:00Z" },
                { "path": "no-id.txt" },
                { "id": "../x", "path": "bad-id.txt" },
            ],
        }));
        assert!(files.enabled);
        let names: Vec<&str> = files.files.iter().map(SessionFile::name).collect();
        assert_eq!(names, ["paper.pdf", "notes.md"]);
        assert_eq!(files.files[0].size, 52000);
        assert!(!SessionFiles::from_json(&json!({ "enabled": false, "files": [] })).enabled);
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_words(512), "512 B");
        assert_eq!(size_words(52_000), "52 KB");
        assert_eq!(size_words(1_400_000), "1.4 MB");
        assert_eq!(size_words(1_073_741_824), "1.1 GB");
    }
}
