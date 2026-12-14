//! A composer's draft held aside: its words, images, files and why it could not send. The app parks the person's draft
//! under its key while something else uses the composer (`workspace/drafts.rs`), such as a queued message being
//! rewritten (`workspace/queued_edit.rs`).

use nexus_desktop_services::attachments::Attachment;
use nexus_workbench::composer_drafts::ComposerDraft;

/// A draft held aside.
#[derive(Clone, Default)]
pub struct ParkedDraft {
    pub text: String,
    pub images: Vec<Attachment>,
    pub files: Vec<Attachment>,
    pub problem: Option<String>,
}
impl ComposerDraft for ParkedDraft {
    fn text(&self) -> &str {
        &self.text
    }
    fn set_text(&mut self, text: String) {
        self.text = text;
    }
    fn has_attachments(&self) -> bool {
        !self.images.is_empty() || !self.files.is_empty()
    }
    fn snapshot(&self) -> Self {
        self.clone()
    }
}

/// The draft the edit shows when the message left the queue: the edit first, then the person's own words and files.
pub fn carried(edit: ParkedDraft, mine: ParkedDraft) -> ParkedDraft {
    let text = match (edit.text.trim(), mine.text.trim()) {
        (_, "") => edit.text,
        ("", _) => mine.text,
        _ => format!("{}\n\n{}", edit.text, mine.text),
    };
    let mut images = edit.images;
    images.extend(mine.images);
    let mut files = edit.files;
    files.extend(mine.files);
    ParkedDraft {
        text,
        images,
        files,
        problem: None,
    }
}

#[cfg(test)]
#[path = "parked_draft_tests.rs"]
mod tests;
