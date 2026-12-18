use super::{Channels, Context, Task, runtime};
use nexus_board_client::Attachment;

/// A remote filename can suggest a name in the save dialog, never a directory.
pub(super) fn save_name(name: &str) -> &str {
    let part = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if matches!(part, "" | "." | "..") || part.contains(':') || part.chars().any(char::is_control) {
        "attachment"
    } else {
        part
    }
}

pub(super) struct Download {
    pub id: String,
    _task: Task<()>,
}

impl Channels {
    pub(super) fn download(&mut self, attachment: Attachment, cx: &mut Context<Self>) {
        if self.download.is_some() {
            return;
        }
        let Some(board) = self.board() else { return };
        let id = attachment.id.clone();
        let job = runtime().spawn(async move { board.download(&id).await });
        let name = save_name(&attachment.name).to_owned();
        let pane = self.active_pane();
        self.pane_mut(pane).editor.problem = None;
        let task = cx.spawn(async move |this, cx| {
            let result = job.await;
            if this
                .update(cx, |this, cx| {
                    this.download = None;
                    if this.board().is_none() {
                        return;
                    }
                    match result {
                        Ok(Ok(file)) if file.bytes.len() as u64 == attachment.size => {
                            super::super::artifact_media::download(name, Some(file.bytes.into()), None, cx);
                        }
                        Ok(Ok(_)) => {
                            this.pane_mut(pane).editor.problem = Some("The attachment size changed. Try again.".into())
                        }
                        Ok(Err(error)) => this.pane_mut(pane).editor.problem = Some(error.to_string()),
                        Err(_) => this.pane_mut(pane).editor.problem = Some("The download stopped. Try again.".into()),
                    }
                    cx.notify();
                })
                .is_err()
            {
                log::debug!("Board closed during download");
            }
        });
        self.download = Some(Download {
            id: attachment.id,
            _task: task,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::save_name;

    #[test]
    fn only_offer_a_filename_in_the_save_dialog() {
        assert_eq!(save_name("photos/../résumé.pdf"), "résumé.pdf");
        assert_eq!(save_name(r"C:\private\notes.txt"), "notes.txt");
        for name in ["", ".", "..", "../", "dir/..", "/abs/a:b", "note\n.txt"] {
            assert_eq!(save_name(name), "attachment");
        }
    }
}
