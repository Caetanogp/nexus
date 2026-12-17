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
    pub completing: bool,
    pub draft: Draft,
    pub edit: Option<(String, u64)>,
    pub picker: Option<char>,
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Channel,
    Thread,
}

pub(super) struct Composer {
    pub input: Entity<TextareaState>,
    pub editor: Editor,
    _typing: Subscription,
}

/// A mention being typed at the caret. Leave addresses, source code, quoted material
/// and completed handles alone. Ranges are UTF-8 byte offsets, like TextareaState.
pub(super) fn mention_prefix(value: &str, end: usize) -> Option<usize> {
    let left = value.get(..end)?;
    let start = left.rfind('@')?;
    let word = &left[start + 1..];
    if word.len() > 48
        || !word.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        || (start > 0 && !left[..start].ends_with(char::is_whitespace))
    {
        return None;
    }
    let line = left.rsplit('\n').next().unwrap_or_default();
    if line.trim_start().starts_with('>')
        || line.starts_with("    ")
        || line.starts_with('\t')
        || left.matches("```").count() % 2 == 1
        || left.matches("~~~").count() % 2 == 1
        || line.matches('`').count() % 2 == 1
    {
        return None;
    }
    Some(start)
}

impl Composer {
    pub(super) fn new(pane: Pane, window: &mut Window, cx: &mut Context<Channels>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .submit_on_enter(true)
                .placeholder("Write a message")
        });
        let typing = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send(pane, window, cx),
                InputEvent::Change => {
                    let input = input.read(cx);
                    let range = input.selected_range();
                    let prefix = range.is_empty() && mention_prefix(&input.value(), range.end).is_some();
                    let editor = &mut this.pane_mut(pane).editor;
                    if prefix && editor.picker != Some(':') {
                        editor.picker = Some('@');
                        editor.completing = true;
                    } else if editor.completing {
                        if editor.picker == Some('@') {
                            editor.picker = None;
                        }
                        editor.completing = false;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        Self {
            input,
            editor: Editor::default(),
            _typing: typing,
        }
    }

    pub fn has_draft(&self, cx: &App) -> bool {
        !self.editor.draft.files.is_empty() || !self.input.read(cx).value().trim().is_empty()
    }
}

enum Action {
    Post(NewMessage),
    Edit(String, u64, String),
    Delete(String, u64),
    React(String, String, bool),
    Upload(PathBuf),
}

enum Written {
    Uploaded(Attachment),
    Posted(Box<Message>),
    Updated,
}

async fn run(board: Board, action: Action) -> Result<Written, String> {
    let result = match action {
        Action::Post(post) => {
            return board
                .post(&post)
                .await
                .map(|post| Written::Posted(Box::new(post)))
                .map_err(|e| e.to_string());
        }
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
                .map(Written::Uploaded)
                .map_err(|e| e.to_string());
        }
    };
    result.map(|_| Written::Updated).map_err(|e| e.to_string())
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
        // Leading whitespace can turn a Markdown line into a code example. The
        // send preview and the saved @nexus request must see the same prose.
        let text = self.text.trim_end();
        if text.is_empty() && self.files.is_empty() {
            return None;
        }
        let mut post = match &to.root {
            Some(root) => NewMessage::reply(root, text),
            None => NewMessage::post(to.path.as_ref()?, text),
        };
        post.attachments = self.files.iter().map(|file| file.id.clone()).collect();
        if let Some(previous) = &self.retry
            && previous.place == post.place
            && previous.text == post.text
            && previous.attachments == post.attachments
        {
            return Some(previous.clone());
        }
        post.id = Some(uuid::Uuid::new_v4().to_string());
        self.retry = Some(post.clone());
        Some(post)
    }
}

impl Channels {
    pub(super) fn pane(&self, pane: Pane) -> &Composer {
        match pane {
            Pane::Channel => &self.channel_box,
            Pane::Thread => &self.reply_box,
        }
    }

    pub(super) fn pane_mut(&mut self, pane: Pane) -> &mut Composer {
        match pane {
            Pane::Channel => &mut self.channel_box,
            Pane::Thread => &mut self.reply_box,
        }
    }

    pub(super) fn active_pane(&self) -> Pane {
        if self.destination.root.is_some() {
            Pane::Thread
        } else {
            Pane::Channel
        }
    }

    pub(super) fn focus_current(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.pane(self.active_pane()).input.update(cx, |s, cx| s.focus(w, cx));
    }

    pub(super) fn target(&self, pane: Pane) -> Destination {
        Destination {
            path: self.destination.path.clone(),
            root: if pane == Pane::Thread {
                self.destination.root.clone()
            } else {
                None
            },
        }
    }

    pub(super) fn save_draft(&mut self, pane: Pane, cx: &App) {
        let field = self.pane_mut(pane);
        if field.editor.edit.is_none() {
            let mut draft = std::mem::take(&mut field.editor.draft);
            draft.text = field.input.read(cx).value().to_string();
            if !draft.text.is_empty() || !draft.files.is_empty() {
                self.drafts.insert(self.target(pane), draft);
            }
        }
    }

    pub(super) fn restore_draft(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        // A hidden thread has no destination. It must never consume a stashed channel draft.
        let draft = if pane == Pane::Thread && self.destination.root.is_none() {
            Draft::default()
        } else {
            self.drafts.remove(&self.target(pane)).unwrap_or_default()
        };
        let placeholder = self.placeholder(pane);
        let field = self.pane_mut(pane);
        field.input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_value(draft.text.clone(), window, cx);
        });
        field.editor = Editor {
            draft,
            ..Default::default()
        };
        cx.notify()
    }

    pub(super) fn edit(&mut self, pane: Pane, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        self.save_draft(pane, cx);
        let text = self.editable(&message.text);
        let field = self.pane_mut(pane);
        field.editor = Editor {
            edit: Some((message.id.clone(), message.revision)),
            ..Default::default()
        };
        field.input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx)
        });
        cx.notify()
    }

    pub(super) fn send(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some()
            || self.destination.path.is_none()
            || !self.visible(cx)
            || self.conversations.mode.is_some()
            || self.link.expanded
            || (pane == Pane::Thread && self.destination.root.is_none())
        {
            return;
        }
        let to = self.target(pane);
        let field = self.pane_mut(pane);
        let text = field.input.read(cx).value().to_string();
        if text.chars().count() > 10000 {
            field.editor.problem = Some("Limit messages to 10,000 characters.".into());
            cx.notify();
            return;
        }
        let action = if let Some((id, revision)) = &field.editor.edit {
            if text.trim().is_empty() {
                return;
            }
            Action::Edit(id.clone(), *revision, text)
        } else {
            field.editor.draft.text = text;
            let Some(post) = field.editor.draft.post(&to) else {
                return;
            };
            Action::Post(post)
        };
        self.write(pane, action, window, cx)
    }

    pub(super) fn remove(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if self.deleting.as_ref() == Some(&message.id) {
            self.write(
                self.active_pane(),
                Action::Delete(message.id.clone(), message.revision),
                window,
                cx,
            );
        } else {
            self.deleting = Some(message.id.clone());
            cx.notify();
        }
    }
    pub(super) fn react(&mut self, message: &Message, emoji: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reacting = None;
        let emoji = view::reaction_key(message, &emoji).to_owned();
        let reacted = message
            .reactions
            .get(&emoji)
            .is_some_and(|ids| self.session.as_ref().is_some_and(|s| ids.contains(&s.actor)));
        self.write(
            self.active_pane(),
            Action::React(message.id.clone(), emoji, reacted),
            window,
            cx,
        );
    }

    pub(super) fn attach(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let editor = &self.pane(pane).editor;
        if self.writing.is_some() || editor.edit.is_some() || editor.draft.files.len() >= 10 {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let to = self.target(pane);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            if this
                .update_in(cx, |this, w, cx| {
                    if this.target(pane) == to && this.pane(pane).editor.edit.is_none() {
                        this.write(pane, Action::Upload(path), w, cx)
                    }
                })
                .is_err()
            {
                log::debug!("Board closed during file selection")
            }
        })
        .detach();
    }

    fn write(&mut self, pane: Pane, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        let Some(board) = self.board() else { return };
        let clear = matches!(action, Action::Post(_) | Action::Edit(..));
        let tagged =
            matches!(&action, Action::Post(post) if self.can_request_turn(pane) && sessions::tagged(&post.text));
        if tagged && self.turn_pending(pane) {
            self.pane_mut(pane).editor.problem = Some("Wait for Nexus to acknowledge the previous request.".into());
            cx.notify();
            return;
        }
        let job = runtime().spawn(run(board, action));
        self.pane_mut(pane).editor.problem = None;
        self.deleting = None;
        self.writing = Some(cx.spawn_in(window, async move |this, cx| {
            let result = job.await.unwrap_or_else(|_| Err("The request stopped.".into()));
            if this
                .update_in(cx, |this, window, cx| {
                    this.writing = None;
                    match result {
                        Err(error) => this.pane_mut(pane).editor.problem = Some(error),
                        Ok(Written::Uploaded(file)) => this.pane_mut(pane).editor.draft.files.push(file),
                        Ok(saved) => {
                            if clear {
                                this.restore_draft(pane, window, cx);
                                if this.visible(cx) && !this.nexus.open && this.conversations.mode.is_none() {
                                    this.pane(pane).input.update(cx, |s, cx| s.focus(window, cx));
                                }
                            }
                            if tagged && let Written::Posted(post) = saved {
                                this.tagged_post(&post, window, cx);
                            }
                            this.refresh(window, cx);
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
    use super::{Destination, Draft};
    use nexus_board_client::Place;

    #[test]
    fn sending_a_code_example_keeps_its_indentation_and_never_requests_a_turn() {
        let to = Destination {
            path: Some("dev".into()),
            root: None,
        };
        for example in [
            "    @nexus only an example",
            "\t@nexus do not send",
            "\n    @nexus sample",
        ] {
            let mut draft = Draft {
                text: example.into(),
                ..Default::default()
            };
            let post = draft.post(&to).expect("draft containing a code example");
            assert_eq!(post.text, example);
            assert!(!super::super::sessions::tagged(&post.text));
        }
    }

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
        let first = draft.post(&to).expect("draft with text");
        assert_eq!(first.place, Place::Channel("dev".into()));
        assert_eq!(draft.post(&to), Some(first.clone()));
        to.root = Some("101".into());
        let reply = draft.post(&to).expect("draft with text");
        assert_eq!(reply.place, Place::Reply("101".into()));
        assert_ne!(reply.id, first.id);
        draft.text.push('!');
        assert_ne!(reply.id, draft.post(&to).expect("draft with text").id);
        draft.text.clear();
        assert!(draft.post(&to).is_none());
    }
}
