//! Copies of a server's or cloud machine's files on this computer, for this computer's apps: "Open in default app" on
//! an answer's file chip, and an answer's video in the Artifacts tab's player. The file is read with the calls the
//! side pane reads it with (`wb_file_media` for an image or video, `wb_file_preview` for the rest, an Office file
//! included), so each check the host makes on a read holds. The copy goes in a folder of its own under the system's temporary folder, with the
//! file's own name, so the app shows that name.

use std::path::{Path, PathBuf};

use nexus_workbench::inline_media::{self, Loaded, MediaKind};
use nexus_workbench::output_files::{self, Status};

use super::server::ServerPlace;

const NOT_COPIED: &str = "This file cannot be copied from its machine. Open it in Files instead.";

/// A host from before Office copies.
const OLD_HOST: &str =
    "The Nexus host on this file's machine is too old to copy Office files. Update it, then try again.";

/// Whether "Open in default app" can open a machine's file `path` here: a document or image format this computer's
/// apps open (`output_files::can_open`).
pub fn copyable(path: &str) -> bool {
    output_files::can_open(Path::new(path))
}

/// The name a copy of `path` takes: the path's last part, when it is a plain file name.
pub fn copy_name(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next()?;
    let plain = !name.is_empty() && name != "." && name != ".." && !name.chars().any(char::is_control);
    plain.then_some(name)
}

/// The folder copies go in.
fn copies_dir() -> PathBuf {
    std::env::temp_dir().join("nexus-machine-files")
}

/// Copy `path` from the session's machine here, and answer where the copy is. Slow: run it off the UI thread.
pub async fn copy_here(server: &ServerPlace, path: &str) -> Result<PathBuf, String> {
    if !copyable(path) {
        return Err(NOT_COPIED.into());
    }
    let bytes = read(server, path).await?;
    write_copy(&copies_dir(), path, &bytes)
}

/// The file's bytes: an image or video in pieces (`wb_file_media`), within its kind's cap; else a preview read for a
/// copy (`wb_file_preview`).
async fn read(server: &ServerPlace, path: &str) -> Result<Vec<u8>, String> {
    if inline_media::media_kind(path).is_some() && server.shows_media() {
        let read = inline_media::read_all(path, |offset| {
            let server = server.clone();
            let path = path.to_string();
            async move { server.media(&path, offset).await }
        })
        .await?;
        return match read {
            Loaded::Ready { bytes, .. } => Ok(bytes),
            Loaded::TooLarge { size } => Err(inline_media::too_large(
                inline_media::media_kind(path).unwrap_or(MediaKind::Image),
                size,
            )),
        };
    }
    let preview = server.copy(path).await?;
    if preview.status == Status::Unsupported && output_files::is_office(Path::new(path)) {
        return Err(OLD_HOST.into());
    }
    preview_bytes(&preview)
}

/// What a preview holds whole: an image's, PDF's or Office file's bytes, or the text. A cut text, a file over the preview limit or a
/// format with no preview is not copied.
pub fn preview_bytes(preview: &output_files::Preview) -> Result<Vec<u8>, String> {
    if preview.status == Status::TooLarge {
        return Err(format!(
            "This file is over the {} MB limit for a copy. Open it on its machine.",
            output_files::MAX_MEDIA / 1024 / 1024
        ));
    }
    if preview.status != Status::Ready || preview.truncated {
        return Err(NOT_COPIED.into());
    }
    if let Some(bytes) = preview.bytes() {
        return Ok(bytes);
    }
    preview
        .text
        .as_ref()
        .map(|text| text.as_bytes().to_vec())
        .ok_or_else(|| NOT_COPIED.to_string())
}

/// Write `bytes` to a new folder in `dir`, under `path`'s name.
fn write_copy(dir: &Path, path: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = copy_name(path).ok_or(NOT_COPIED)?;
    let folder = dir.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&folder).map_err(|error| format!("Could not copy the file here: {error}"))?;
    let copy = folder.join(name);
    std::fs::write(&copy, bytes).map_err(|error| format!("Could not copy the file here: {error}"))?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(status: Status, text: Option<&str>, data: Option<&[u8]>, truncated: bool) -> output_files::Preview {
        use base64::Engine as _;
        output_files::Preview {
            path: "/srv/api/x".into(),
            media_type: "text/plain".into(),
            size: 1,
            outside_project: false,
            text: text.map(str::to_string),
            data: data.map(|data| base64::engine::general_purpose::STANDARD.encode(data)),
            truncated,
            status,
            offset: None,
        }
    }

    #[test]
    fn documents_office_files_and_media_copy_and_code_does_not() {
        for path in [
            "report.pdf",
            "shot.PNG",
            "clip.mp4",
            "notes.md",
            "data.csv",
            "page.html",
            "deck.pptx",
            "sheet.xlsx",
            "letter.docx",
            "letter.rtf",
        ] {
            assert!(copyable(path), "{path}");
        }
        for path in ["main.rs", "run.sh", "macro.docm", "Makefile"] {
            assert!(!copyable(path), "{path}");
        }
    }

    #[test]
    fn a_copy_keeps_a_plain_file_name_only() {
        assert_eq!(copy_name("out/report.pdf"), Some("report.pdf"));
        assert_eq!(copy_name("C:\\out\\shot.png"), Some("shot.png"));
        assert_eq!(copy_name("out/"), None);
        assert_eq!(copy_name("out/.."), None);
        assert_eq!(copy_name("bad\nname.png"), None);
    }

    #[test]
    fn only_a_whole_ready_preview_is_copied() {
        assert_eq!(
            preview_bytes(&preview(Status::Ready, Some("# Hi"), None, false)),
            Ok(b"# Hi".to_vec())
        );
        assert_eq!(
            preview_bytes(&preview(Status::Ready, None, Some(&[1, 2]), false)),
            Ok(vec![1, 2])
        );
        assert!(preview_bytes(&preview(Status::Ready, Some("cut"), None, true)).is_err());
        assert!(preview_bytes(&preview(Status::TooLarge, None, None, false)).is_err());
        assert!(preview_bytes(&preview(Status::Unsupported, None, None, false)).is_err());
    }

    #[test]
    fn each_copy_gets_its_own_folder_under_the_files_name() {
        let dir = std::env::temp_dir().join(format!("nexus-copies-test-{}", uuid::Uuid::new_v4()));
        let first = write_copy(&dir, "out/report.pdf", b"one").expect("first copy");
        let second = write_copy(&dir, "out/report.pdf", b"two").expect("second copy");
        assert_ne!(first, second);
        assert_eq!(first.file_name().and_then(|name| name.to_str()), Some("report.pdf"));
        assert_eq!(std::fs::read(&second).expect("read the copy"), b"two");
        assert!(write_copy(&dir, "out/", b"x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
