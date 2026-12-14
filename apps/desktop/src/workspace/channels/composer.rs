use super::*;
use nexus_board_client::{Attachment, NewMessage};
use std::{io::Read, path::PathBuf};

#[derive(Default)]
pub(super) struct Draft {
    text: String,
    pub files: Vec<Attachment>,
    retry: Option<NewMessage>,
}

#[derive(Default)]
pub(super) struct Editor {
    pub draft: Draft,
    pub edit: Option<(String, u64)>,
    pub delete: Option<String>,
    pub picker: Option<char>,
    pub problem: Option<String>,
}

enum Action {
    Post(NewMessage),
    Edit(String, u64, String),
    Delete(String, u64),
    React(String, String, bool),
    Upload(PathBuf),
}

async fn run(board: Board, action: Action) -> Result<Option<Attachment>, String> {
    let result = match action {
        Action::Post(post) => board.post(&post).await.map(|_| ()),
        Action::Edit(id, revision, text) => board.edit(&id, &text, Some(revision)).await,
        Action::Delete(id, revision) => board.delete(&id, Some(revision)).await,
        Action::React(id, emoji, true) => board.unreact(&id, &emoji).await,
        Action::React(id, emoji, false) => board.react(&id, &emoji).await,
        Action::Upload(path) => {
            let name = path.file_name().ok_or("Select a file.")?.to_string_lossy().into_owned();
            let data = tokio::task::spawn_blocking(move || read_file(path))
                .await
                .map_err(|_| "Could not read the file.")??;
            let mime = crate::attachments::image_type(&name)
                .or_else(|| crate::attachments::data_file_type(&name))
                .unwrap_or("application/octet-stream");
            return board
                .upload(&name, mime, data)
                .await
                .map(Some)
                .map_err(|e| e.to_string());
        }
    };
    result.map(|_| None).map_err(|e| e.to_string())
}

fn read_file(path: PathBuf) -> Result<Vec<u8>, String> {
    const MAX: u64 = 4 * 1024 * 1024;
    if !path.is_file() {
        return Err("Select a regular file.".into());
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX {
        return Err("Files can be up to 4 MB.".into());
    }
    Ok(data)
}

impl Draft {
    fn post(&mut self, to: &Destination) -> Option<NewMessage> {
        let text = self.text.trim();
        if text.is_empty() && self.files.is_empty() {
            return None;
        }
        let mut post = match &to.root {
            Some(root) => NewMessage::reply(root, text),
            None => NewMessage::post(to.path.as_ref()?, text),
        };
        post.attachments = self.files.iter().map(|file| file.id.clone()).collect();
        if let Some(previous) = &self.retry {
            if previous.place == post.place && previous.text == post.text && previous.attachments == post.attachments {
                return Some(previous.clone());
            }
        }
        post.id = Some(uuid::Uuid::new_v4().to_string());
        self.retry = Some(post.clone());
        Some(post)
    }
}

impl Channels {
    pub(super) fn save_draft(&mut self, cx: &App) {
        if self.editor.edit.is_none() {
            let mut draft = std::mem::take(&mut self.editor.draft);
            draft.text = self.input.read(cx).value().to_string();
            if !draft.text.is_empty() || !draft.files.is_empty() {
                self.drafts.insert(self.destination.clone(), draft);
            }
        }
    }
    pub(super) fn restore_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.drafts.remove(&self.destination).unwrap_or_default();
        self.input
            .update(cx, |state, cx| state.set_value(draft.text.clone(), window, cx));
        self.editor = Editor {
            draft,
            ..Default::default()
        };
        cx.notify()
    }
    pub(super) fn edit(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        self.save_draft(cx);
        self.editor = Editor {
            edit: Some((message.id.clone(), message.revision)),
            ..Default::default()
        };
        self.input.update(cx, |state, cx| {
            state.set_value(message.text.clone(), window, cx);
            state.focus(window, cx)
        });
        cx.notify()
    }
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() || self.destination.path.is_none() {
            return;
        }
        let text = self.input.read(cx).value().to_string();
        if text.chars().count() > 10000 {
            self.editor.problem = Some("Limit messages to 10,000 characters.".into());
            cx.notify();
            return;
        }
        let action = if let Some((id, revision)) = &self.editor.edit {
            if text.trim().is_empty() {
                return;
            }
            Action::Edit(id.clone(), *revision, text)
        } else {
            self.editor.draft.text = text;
            let Some(post) = self.editor.draft.post(&self.destination) else {
                return;
            };
            Action::Post(post)
        };
        self.write(action, window, cx)
    }

    pub(super) fn remove(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.delete.as_ref() == Some(&message.id) {
            self.write(Action::Delete(message.id.clone(), message.revision), window, cx);
        } else {
            self.editor.delete = Some(message.id.clone());
            cx.notify();
        }
    }
    pub(super) fn react(&mut self, message: &Message, emoji: String, window: &mut Window, cx: &mut Context<Self>) {
        let reacted = message
            .reactions
            .get(&emoji)
            .is_some_and(|ids| self.session.as_ref().is_some_and(|s| ids.contains(&s.actor)));
        self.write(Action::React(message.id.clone(), emoji, reacted), window, cx);
    }

    pub(super) fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() || self.editor.edit.is_some() || self.editor.draft.files.len() >= 10 {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let to = self.destination.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.into_iter().next() {
                    if this
                        .update_in(cx, |this, w, cx| {
                            if this.destination == to && this.editor.edit.is_none() {
                                this.write(Action::Upload(path), w, cx)
                            }
                        })
                        .is_err()
                    {
                        log::debug!("Board closed during file selection")
                    }
                }
            }
        })
        .detach();
    }

    fn write(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        let Some(board) = self.board() else { return };
        let clear = matches!(action, Action::Post(_) | Action::Edit(..));
        let job = runtime().spawn(run(board, action));
        self.editor.problem = None;
        self.editor.delete = None;
        self.writing = Some(cx.spawn_in(window, async move |this, cx| {
            let result = job.await.unwrap_or_else(|_| Err("The request stopped.".into()));
            if this
                .update_in(cx, |this, window, cx| {
                    this.writing = None;
                    match result {
                        Err(error) => this.editor.problem = Some(error),
                        Ok(Some(file)) => this.editor.draft.files.push(file),
                        Ok(None) => {
                            if clear {
                                this.restore_draft(window, cx);
                            }
                            this.refresh(cx);
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                log::debug!("Board closed during a write")
            }
        }));
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_board_client::Place;
    #[test]
    fn retry_only_reuses_the_key_for_the_same_message() {
        let mut draft = Draft {
            text: "hi".into(),
            ..Default::default()
        };
        let mut to = Destination {
            path: Some("dev".into()),
            root: None,
        };
        let first = draft.post(&to).unwrap();
        assert_eq!(first.place, Place::Channel("dev".into()));
        assert_eq!(draft.post(&to), Some(first.clone()));
        to.root = Some("101".into());
        let reply = draft.post(&to).unwrap();
        assert_eq!(reply.place, Place::Reply("101".into()));
        assert_ne!(reply.id, first.id);
        draft.text.push('!');
        assert_ne!(reply.id, draft.post(&to).unwrap().id);
        draft.text.clear();
        assert!(draft.post(&to).is_none());
    }
}
