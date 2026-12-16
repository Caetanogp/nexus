//! A message that did not go (a cancelled or failed send) goes back to its composer: its text ahead of what was typed
//! since, and every one of its files ahead of files attached since. The app's `workspace/uploads.rs` and the side
//! chat's composer use these rules.

use crate::attachments::Draft;

/// After a cancel or a failure: every one of the message's files, ready to send again.
pub fn kept(mut draft: Draft) -> Draft {
    draft.upload = None;
    draft
}

/// The text of a message that did not go, back in the composer ahead of what was typed since; None when it had none.
/// The side chat's composer puts a message back the same way (the app's `side_chat/commands.rs`).
pub fn restored(sent: &str, typed: &str) -> Option<String> {
    if sent.trim().is_empty() {
        return None;
    }
    Some(if typed.trim().is_empty() {
        sent.to_string()
    } else {
        format!("{sent}\n\n{typed}")
    })
}

/// `front`'s attachments ahead of `back`'s, as the composer shows them.
pub fn ahead(front: Draft, back: Draft) -> Draft {
    Draft {
        images: front.images.into_iter().chain(back.images).collect(),
        files: front.files.into_iter().chain(back.files).collect(),
        upload: None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ahead, kept};
    use crate::attachments::{Attachment, Draft};

    fn file(id: u64, name: &str) -> Attachment {
        Attachment {
            artifact: None,
            id,
            name: name.into(),
            bytes: Arc::new(vec![0; 4]),
            media_type: None,
            thumbnail: None,
        }
    }

    /// A cancel keeps every file, the cancelled one too: ready to send again.
    #[test]
    fn a_cancel_keeps_every_file() {
        let draft = Draft {
            images: vec![],
            files: vec![file(1, "a.bin"), file(2, "b.bin")],
            upload: Some(Arc::default()),
        };
        let kept = kept(draft);
        assert_eq!(kept.files.iter().map(|file| file.id).collect::<Vec<_>>(), [1, 2]);
        assert!(kept.upload.is_none());
    }

    #[test]
    fn kept_files_go_ahead_of_files_attached_since() {
        let sent = Draft {
            files: vec![file(1, "sent.bin")],
            ..Draft::default()
        };
        let since = Draft {
            files: vec![file(2, "new.bin")],
            ..Draft::default()
        };
        let names: Vec<_> = ahead(sent, since).files.into_iter().map(|file| file.name).collect();
        assert_eq!(names, ["sent.bin", "new.bin"]);
    }
}
