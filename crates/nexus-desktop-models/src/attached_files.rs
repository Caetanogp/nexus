//! The files a Code session's message carried, read back from its text. `nexus_workbench::attachments::prepare` saves
//! each file on the session's computer and adds an "Attached files" list of names and paths to the end of the text, so
//! the agent can read them. That list is for the agent: [`split`] reads it back, so a sent or reloaded message shows a
//! card for each file instead of the paths. Plain data, no UI, so the tests below check it directly.

use std::path::Path;

/// The list's first line, as `prepare` writes it. [`split`] looks for it, so it never changes.
const HEADER: &str = "Attached files (on this session's computer):";

/// One file of a sent message: the name the person attached, and where the session saved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentFile {
    pub name: String,
    pub path: String,
}

impl SentFile {
    /// The file's kind, from its name ([`kind`]).
    pub fn kind(&self) -> Kind {
        kind(&self.name)
    }

    /// The saved file, to attach again under the name the person gave it (the saved one starts with its place).
    pub fn incoming(&self) -> nexus_desktop_services::attachments::Incoming {
        nexus_desktop_services::attachments::Incoming {
            name: self.name.clone(),
            ..nexus_desktop_services::attachments::from_path(Path::new(&self.path))
        }
    }
}

/// What Edit and Rewind put back of a sent message: when every file it carried is still on this computer, the text
/// without the list, and the files to attach again as the draft's own; otherwise (a server's session, or files since
/// deleted) the whole text, so the agent is still told where they are.
pub fn restorable(text: &str, here: impl Fn(&Path) -> bool) -> (String, Vec<SentFile>) {
    let (body, files) = split(text);
    if files.is_empty() || !files.iter().all(|file| here(Path::new(&file.path))) {
        return (text.to_string(), Vec::new());
    }
    (body, files)
}

/// One line of the list: `- "name": "path"`, each a JSON string (`prepare` quotes them so any name reads back).
fn parse(line: &str) -> Option<SentFile> {
    let rest = line.strip_prefix("- ")?;
    let mut strings = serde_json::Deserializer::from_str(rest).into_iter::<String>();
    let name = strings.next()?.ok()?;
    let after = rest.get(strings.byte_offset()..)?.strip_prefix(": ")?;
    let path: String = serde_json::from_str(after).ok()?;
    (!name.is_empty() && !path.is_empty()).then_some(SentFile { name, path })
}

/// Where the list starts in `text`, when it has one that [`split`] reads.
pub fn block_start(text: &str) -> Option<usize> {
    let at = if text.starts_with(HEADER) {
        0
    } else {
        text.rfind(&format!("\n\n{HEADER}"))?
    };
    (!split(text).1.is_empty()).then_some(at)
}

/// A message's own text and the files it carried. The list is the text's end: every line after its header names a
/// file. A text without a whole list is all text.
pub fn split(text: &str) -> (String, Vec<SentFile>) {
    let (body, list) = if let Some(list) = text.strip_prefix(HEADER) {
        ("", list)
    } else if let Some(at) = text.rfind(&format!("\n\n{HEADER}")) {
        (&text[..at], &text[at + 2 + HEADER.len()..])
    } else {
        return (text.to_string(), Vec::new());
    };
    let files: Option<Vec<SentFile>> = list.lines().skip(1).map(parse).collect();
    match files {
        Some(files) if !files.is_empty() => (body.trim_end().to_string(), files),
        _ => (text.to_string(), Vec::new()),
    }
}

/// The files a person attached, without the sources of the artifacts the message referenced: those were sent as files
/// too (`attachments::Draft::take_artifacts`), and show as the artifacts' own chips.
pub fn without_artifact_sources(
    files: Vec<SentFile>,
    refs: &[nexus_desktop_services::artifact_refs::ArtifactRef],
) -> Vec<SentFile> {
    files
        .into_iter()
        .filter(|file| !refs.iter().any(|reference| reference.source_file() == file.name))
        .collect()
}

/// What a file is, for its card: a short label on its tile ("PDF") and a word under its name ("PDF", "Word").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    pub label: String,
    pub word: &'static str,
}

/// A file's kind by its extension. One this does not know shows its extension, up to four letters, as "File".
pub fn kind(name: &str) -> Kind {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let (label, word) = match extension.as_str() {
        "pdf" => ("PDF", "PDF"),
        "doc" | "docx" | "odt" | "rtf" => ("DOC", "Word"),
        "xls" | "xlsx" | "ods" => ("XLS", "Spreadsheet"),
        "ppt" | "pptx" | "odp" | "key" => ("PPT", "Slides"),
        "md" | "markdown" => ("MD", "Markdown"),
        "txt" | "log" => ("TXT", "Text"),
        "csv" => ("CSV", "CSV"),
        "tsv" => ("TSV", "TSV"),
        "json" | "jsonl" => ("JSON", "JSON"),
        "yaml" | "yml" | "toml" | "xml" => (extension.as_str(), "Data"),
        "html" | "htm" => ("HTML", "HTML"),
        "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" => ("ZIP", "Archive"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "heic" => ("IMG", "Image"),
        "mp4" | "mov" | "webm" | "mkv" => ("VID", "Video"),
        "mp3" | "wav" | "m4a" | "ogg" | "flac" => ("AUD", "Audio"),
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "rb" | "java" | "kt" | "swift" | "c" | "h" | "cpp"
        | "cs" | "sh" | "sql" | "css" => (extension.as_str(), "Code"),
        "" => ("FILE", "File"),
        _ => (extension.as_str(), "File"),
    };
    Kind {
        label: label.chars().take(4).collect::<String>().to_ascii_uppercase(),
        word,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use nexus_workbench::attachments::{FileInput, prepare};

    fn inline(name: &str) -> FileInput {
        FileInput {
            name: name.into(),
            data: Some(base64::engine::general_purpose::STANDARD.encode(b"x")),
            upload: None,
        }
    }

    /// What the session's agent got, as `prepare` writes it, reads back as the text and the files, whatever the names.
    #[test]
    fn the_list_prepare_writes_reads_back_as_its_files() {
        let root = std::env::temp_dir().join(format!("nexus-attached-files-{}", uuid::Uuid::new_v4()));
        // Windows can't store a name with `"` or `:`, so there the quoted name is left to
        // `a_quoted_name_reads_back_from_its_json`.
        let names: Vec<&str> = [
            "Proposta_TCC.pdf",
            "README.md",
            "a \"quoted\": name.doc",
            "relatório ünïcode.txt",
        ]
        .into_iter()
        .filter(|name| cfg!(not(windows)) || !name.contains(['"', ':']))
        .collect();
        let files: Vec<FileInput> = names.iter().map(|name| inline(name)).collect();
        let (sent, _) = prepare(&root, "t_1", "What is this?", &files).unwrap_or_else(|e| panic!("{e}"));
        let (text, read) = split(&sent);
        assert_eq!(text, "What is this?");
        assert_eq!(read.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), names);
        assert!(read.iter().all(|file| Path::new(&file.path).exists()), "{read:?}");
        assert_eq!(block_start(&sent), Some("What is this?".len()));
        // A message of files only has no text.
        let (sent, _) = prepare(&root, "t_1", "", &files[..1]).unwrap_or_else(|e| panic!("{e}"));
        let (text, read) = split(&sent);
        assert_eq!((text.as_str(), read.len()), ("", 1));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A name with quotes and a colon, JSON-escaped as `prepare` writes it, reads back whole on every platform.
    #[test]
    fn a_quoted_name_reads_back_from_its_json() {
        let name = "a \"quoted\": name.doc";
        let path = "C:\\s\\1-a \"quoted\": name.doc";
        let sent = format!(
            "Hi\n\n{HEADER}\n- {}: {}",
            serde_json::json!(name),
            serde_json::json!(path)
        );
        assert_eq!(
            split(&sent),
            (
                "Hi".to_string(),
                vec![SentFile {
                    name: name.into(),
                    path: path.into()
                }]
            )
        );
    }

    #[test]
    fn text_that_only_looks_like_a_list_stays_text() {
        for text in [
            "Hello",
            "Hi\n\nAttached files (on this session's computer):",
            "Hi\n\nAttached files (on this session's computer):\n- not a file",
            "Hi\n\nAttached files (on this session's computer):\n- \"a\": \"/a\"\nand then more words",
            "Hi\n\nAttached files (on this session's computer):\n- \"a\" \"/a\"",
        ] {
            assert_eq!(split(text), (text.to_string(), Vec::new()), "{text}");
            assert_eq!(block_start(text), None);
        }
    }

    /// An artifact's source went to the agent as a file too; its chip shows it, so it gets no card.
    #[test]
    fn an_artifacts_source_is_not_a_file_card() {
        use nexus_desktop_services::artifact_refs::{self, ArtifactRef, Reader, Target};
        let plan = ArtifactRef {
            title: "Plan".into(),
            kind: "Doc".into(),
            target: Target::Page("pag_1".into()),
            version: Some(1),
            link: None,
        };
        let text = artifact_refs::with_block("Read it", std::slice::from_ref(&plan), Reader::Chat);
        let sent = format!(
            "{text}\n\n{HEADER}\n- \"{}\": \"/tmp/a/1-x\"\n- \"notes.txt\": \"/tmp/a/2-notes.txt\"",
            plan.source_file()
        );
        let (body, files) = split(&sent);
        let (body, refs) = artifact_refs::split(&body);
        assert_eq!(body, "Read it");
        let files = without_artifact_sources(files, &refs);
        assert_eq!(
            files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(),
            ["notes.txt"]
        );
    }

    /// Edit and Rewind take the files back as attachments only when all of them are still here.
    #[test]
    fn files_come_back_only_when_all_are_here() {
        let sent = format!("Look\n\n{HEADER}\n- \"a.pdf\": \"/s/1-a.pdf\"\n- \"b.md\": \"/s/2-b.md\"");
        let (text, files) = restorable(&sent, |_| true);
        assert_eq!(text, "Look");
        assert_eq!(files[0].incoming().name, "a.pdf");
        assert_eq!(
            restorable(&sent, |path| path.ends_with("1-a.pdf")),
            (sent.clone(), Vec::new())
        );
        assert_eq!(restorable("Plain", |_| true), ("Plain".to_string(), Vec::new()));
    }

    #[test]
    fn a_kind_reads_from_the_extension() {
        assert_eq!(
            kind("thesis.PDF"),
            Kind {
                label: "PDF".into(),
                word: "PDF"
            }
        );
        assert_eq!(kind("Template_V6.doc").word, "Word");
        assert_eq!(
            kind("main.rs"),
            Kind {
                label: "RS".into(),
                word: "Code"
            }
        );
        assert_eq!(
            kind("archive.parquet"),
            Kind {
                label: "PARQ".into(),
                word: "File"
            }
        );
        assert_eq!(
            kind("Makefile"),
            Kind {
                label: "FILE".into(),
                word: "File"
            }
        );
    }
}
