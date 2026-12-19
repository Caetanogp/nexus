//! A sent message's large files while they go up in pieces: each such file's chip shows how much has gone, and its ✕ cancels the send. The pieces and
//! the counting are `nexus_workbench::attachment_upload`'s; this file shows them and puts things back after a cancel.
//!
//! A cancel stops the upload and deletes what went up; the message is not sent. Every file
//! stays: in an open session the text and all the files go back to the composer, and a new session's start fails
//! with the cancel, its Try again and Edit still holding them all.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::attachment_upload::{CANCELLED, Outcome, UploadRun};

use super::{View, Workspace};
use crate::attachments::Draft;
use crate::palette::Palette;
pub(super) use crate::services::put_back::{ahead, kept, restored};

/// Under a message whose files did not go, back in its session's draft.
const FILES_FAILED: &str = "The files did not send. The message is back in this draft.";

/// How often the chips read the upload's progress while it runs.
const POLL: Duration = Duration::from_millis(100);

/// What the composer shows after the person sends files in pieces, until the upload ends.
pub(super) struct Uploading {
    /// The Code view the message was sent from: a session's id, or a new session's draft id.
    view: String,
    text: String,
    draft: Draft,
    run: Arc<UploadRun>,
}

/// A refused send's reason for the person. The session's computer names a session it does not have by its id
/// ("No session cs_….", nexus-workbench), which says nothing to them.
fn in_words(error: String) -> String {
    let id = error.strip_prefix("No session ").map(|rest| rest.trim_end_matches('.'));
    match id {
        Some(id) if !id.is_empty() && !id.contains(' ') => {
            crate::i18n::tr("This session is no longer on its machine.").to_string()
        }
        _ => error,
    }
}

impl Workspace {
    /// Give `draft` an upload the chips follow when a file goes in pieces. Call [`Workspace::upload_view`] once the
    /// view that sent it is open.
    pub(super) fn begin_upload(&mut self, draft: &mut Draft, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !draft.sends_in_pieces() {
            return;
        }
        let run = Arc::new(UploadRun::default());
        draft.upload = Some(run.clone());
        self.uploading.push(Uploading {
            view: String::new(),
            text: text.to_string(),
            draft: draft.clone(),
            run: run.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let running = this.update_in(cx, |this, window, cx| {
                    let Some(ix) = this.uploading.iter().position(|up| Arc::ptr_eq(&up.run, &run)) else {
                        return false;
                    };
                    if let Some(outcome) = run.outcome() {
                        this.upload_ended(ix, outcome, window, cx);
                    }
                    cx.notify();
                    run.outcome().is_none()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The upload belongs to the Code view open now.
    pub(super) fn upload_view(&mut self) {
        if let View::Code(view) = &self.view {
            for up in self.uploading.iter_mut().filter(|up| up.view.is_empty()) {
                up.view = view.id.clone();
            }
        }
    }

    fn view_upload(&self) -> Option<&Uploading> {
        let View::Code(view) = &self.view else {
            return None;
        };
        self.uploading.iter().find(|up| up.view == view.id)
    }

    /// Whether a send of files in pieces still runs in the open view: its composer waits for it. Other sessions send
    /// meanwhile.
    pub(super) fn uploading(&self) -> bool {
        self.view_upload().is_some()
    }

    /// A cloud start can fail before uploading begins, so its tracker has no outcome yet.
    pub(super) fn fail_start_upload(&mut self, draft: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.uploading.iter().position(|up| up.view == draft) {
            self.upload_ended(ix, Outcome::Failed, window, cx);
        }
    }

    /// A new session's start whose files have not finished going up: a failure of the start ends them too. A local
    /// start can fail before its upload begins (the worktree's bases), and then its tracker never gets an outcome.
    pub(super) fn start_upload_unsettled(&self, draft: &str) -> bool {
        self.uploading
            .iter()
            .any(|up| up.view == draft && up.run.outcome().is_none())
    }

    fn upload_ended(&mut self, ix: usize, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        let up = self.uploading.remove(ix);
        if outcome == Outcome::Uploaded {
            return;
        }
        let open = matches!(&self.view, View::Code(view) if view.id == up.view);
        if !open {
            // Another view is open: a session message goes back to that session's own draft, so it is never lost and
            // never lands in the open composer. A new session's start keeps its own text (its Try again and Edit).
            if !up.view.starts_with("draft-") {
                let note = if matches!(outcome, Outcome::Cancelled(_)) {
                    CANCELLED
                } else {
                    FILES_FAILED
                };
                self.put_back_elsewhere(&up.view, up.text, kept(up.draft), note, window, cx);
            }
            return;
        }
        let View::Code(view) = &mut self.view else {
            return;
        };
        // A new session that has not started: its start fails with the cancel, and keeps its files.
        if let Some(pending) = &mut view.pending {
            let draft = std::mem::take(&mut pending.new.attachments);
            pending.new.attachments = kept(draft);
            return;
        }
        self.draft = ahead(kept(up.draft), std::mem::take(&mut self.draft));
        // What was typed since stays, under the message's text.
        let typed = self.composer.text.read(cx).value().to_string();
        if let Some(value) = restored(&up.text, &typed) {
            self.composer
                .text
                .update(cx, |state, cx| state.set_value(value, window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = false);
        }
        if matches!(outcome, Outcome::Cancelled(_)) {
            self.composer
                .edit(cx, |composer, _| composer.note = Some(CANCELLED.into()));
        }
    }

    /// A message the core did not take (`CodeEvent::Unsent`): its text and files go back to the composer of its open
    /// session, ahead of what was typed since, with the reason under it. With another session open, they go back to that
    /// session's own draft (`put_back_elsewhere`). Files that failed in pieces were put back already (`upload_ended`).
    pub(super) fn unsent(
        &mut self,
        thread_id: &str,
        text: String,
        attachments: Draft,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let error = in_words(error);
        let open = matches!(&self.view, View::Code(view) if view.id == thread_id && view.pending.is_none());
        let upload = attachments.upload.as_ref().and_then(|run| run.outcome());
        if let Some(outcome) = upload
            && outcome != Outcome::Uploaded
        {
            // `upload_ended` put the message back already. Its reason shows only in its own session.
            if open && !matches!(outcome, Outcome::Cancelled(_)) {
                self.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
            }
            return;
        }
        if !open {
            let note = format!("{error} The message was not sent; it is back in this draft.");
            self.put_back_elsewhere(thread_id, text, kept(attachments), &note, window, cx);
            return;
        }
        self.draft = ahead(kept(attachments), std::mem::take(&mut self.draft));
        let typed = self.composer.text.read(cx).value().to_string();
        if let Some(value) = restored(&text, &typed) {
            self.composer
                .text
                .update(cx, |state, cx| state.set_value(value, window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = false);
        }
        self.composer.edit(cx, |composer, _| {
            composer.note = Some(format!("{error} The message was not sent; it is back in the composer.").into())
        });
    }

    /// A message a cloud machine refused while its session is open stays at the transcript's end with "Not sent", why,
    /// Try again and Edit (`cloud_outgoing.rs`), so it never jumps into the composer. Elsewhere, or when its files
    /// failed, it goes back as any refused message ([`Workspace::unsent`]).
    pub(super) fn cloud_unsent(
        &mut self,
        thread_id: &str,
        text: String,
        attachments: Draft,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = matches!(&self.view, View::Code(view) if view.id == thread_id && view.pending.is_none());
        let uploaded = attachments
            .upload
            .as_ref()
            .and_then(|run| run.outcome())
            .is_none_or(|outcome| outcome == Outcome::Uploaded);
        if !open || !uploaded {
            self.unsent(thread_id, text, attachments, error, window, cx);
            return;
        }
        let refused = crate::outgoing::Refused {
            text,
            attachments: kept(attachments),
            error: in_words(error),
        };
        self.cloud_ui.outgoing.refuse(thread_id, refused);
        cx.notify();
    }

    /// Try again on refused message `ix` of the open session: it goes as a new send, with a new id, where a new send
    /// would show. Behind a message on its way, it waits here as a new send would (`outgoing.rs`).
    pub(super) fn retry_refused(&mut self, ix: usize, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let after = crate::outgoing::last_logged(view.loaded, &view.blocks);
        let Some((runs, route)) = self.routed(&view.id) else {
            return;
        };
        let id = route.thread().to_string();
        let Some(message) = self.cloud_ui.outgoing.take_refused(&id, ix) else {
            return;
        };
        self.sending_to_cloud(&id, cx);
        let queued = self.code_running();
        if let Some((text, attachments)) = self.hold_behind(&id, message.text, message.attachments, queued) {
            let message_id = nexus_desktop_sessions::send_once::new_id();
            let place = self.cloud_ui.outgoing.place_for(&id, queued);
            let outgoing = &mut self.cloud_ui.outgoing;
            outgoing.sent(&id, message_id.clone(), text.clone(), after, place);
            runs.send(&route, message_id, text, attachments, queued);
        }
        cx.notify();
    }

    /// Edit on refused message `ix` of the open session: it goes back to the composer, ahead of what is typed there.
    pub(super) fn edit_refused(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let id = view.id.clone();
        let Some(message) = self.cloud_ui.outgoing.take_refused(&id, ix) else {
            return;
        };
        self.draft = ahead(message.attachments, std::mem::take(&mut self.draft));
        let typed = self.composer.text.read(cx).value().to_string();
        if let Some(value) = restored(&message.text, &typed) {
            self.composer
                .text
                .update(cx, |state, cx| state.set_value(value, window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = false);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// A message session `thread_id` did not take, while another place is open: back in that session's own draft,
    /// with `note` under it there. Only with no draft store at all (no account yet) does it go ahead of the open
    /// composer's text, as the last place where it is not lost. The clipboard is never written: it holds what the person copied.
    fn put_back_elsewhere(
        &mut self,
        thread_id: &str,
        text: String,
        attachments: Draft,
        note: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() && attachments.is_empty() {
            return;
        }
        if self.return_to_session_draft(thread_id, text.clone(), attachments.clone(), note, window, cx) {
            return;
        }
        self.draft = ahead(attachments, std::mem::take(&mut self.draft));
        let typed = self.composer.text.read(cx).value().to_string();
        if let Some(value) = restored(&text, &typed) {
            self.composer
                .text
                .update(cx, |state, cx| state.set_value(value, window, cx));
            self.composer.edit(cx, |composer, _| composer.empty = false);
        }
        self.composer.set_note(Some(note.to_string().into()), cx);
    }

    /// The sent message's files, over the composer, while they go up.
    pub(super) fn render_uploading(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let up = self.view_upload()?;
        let workspace = cx.weak_entity();
        let cancel: Rc<dyn Fn(u64, &mut Window, &mut App)> = Rc::new(move |id, _, cx| {
            let _ = workspace.update(cx, |this, cx| {
                if let Some(up) = this.view_upload() {
                    up.run.cancel(id);
                }
                cx.notify();
            });
        });
        Some(
            div()
                .pt(px(14.))
                .pr(px(12.))
                .pl(px(16.))
                .child(super::composer::attachment_chips(
                    "uploading",
                    &up.draft,
                    palette,
                    None,
                    Some(cancel),
                    None,
                ))
                .into_any_element(),
        )
    }
}

// Linux only, as the service tests whose fixture it shares (`first_connection_tests`).
#[cfg(all(test, target_os = "linux"))]
#[path = "unsent_tests.rs"]
mod unsent_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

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

    fn workspace(
        cx: &mut gpui_kit::TestAppContext,
    ) -> (gpui_kit::Entity<super::Workspace>, &mut gpui_kit::VisualTestContext) {
        use super::super::{Workspace, machine_source::MachineSource};

        cx.update(gpui_kit::init);
        let (gateway, _gateway_events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let gateway: Arc<dyn crate::backend::Backend> = Arc::new(gateway);
        cx.add_window_view(|window, cx| {
            let mut workspace =
                Workspace::with_machine_source(gateway, events, arrivals, false, MachineSource::isolated(), window, cx);
            // No Code store poll: its reads run on the process-wide `nexus-code` runtime, outside the test scheduler.
            workspace._code_poll = gpui_kit::Task::ready(());
            workspace
        })
    }

    /// A cancelled send of large files puts its text back even when the next message was typed meanwhile,
    /// ahead of it, as a message the core did not take does (`unsent`). It dropped the sent text.
    #[gpui_kit::test]
    fn a_cancel_keeps_the_sent_text_ahead_of_what_was_typed_since(cx: &mut gpui_kit::TestAppContext) {
        use super::super::View;
        use nexus_workbench::attachment_upload::Outcome;

        let (workspace, cx) = workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.view = View::Code(crate::workspace::code_view::new_code_view(
                "thread-1".into(),
                window,
                cx,
            ));
            workspace
                .composer
                .text
                .update(cx, |state, cx| state.set_value("the next one", window, cx));
            workspace.composer.edit(cx, |composer, _| composer.empty = false);
            workspace.uploading = vec![super::Uploading {
                view: "thread-1".into(),
                text: "look at these logs".into(),
                draft: Draft {
                    files: vec![file(1, "big.log")],
                    ..Draft::default()
                },
                run: Arc::default(),
            }];
            workspace.upload_ended(0, Outcome::Cancelled(1), window, cx);

            assert_eq!(
                workspace.composer.text.read(cx).value().to_string(),
                "look at these logs\n\nthe next one"
            );
            assert_eq!(workspace.draft.files.len(), 1, "the file is back too");
        });
    }

    /// A failed send of large files from a session that is no longer open keeps its text, and leaves the clipboard
    /// alone. It was dropped once, then written over what the person had copied.
    #[gpui_kit::test]
    fn a_failure_in_a_closed_session_keeps_the_text_and_leaves_the_clipboard(cx: &mut gpui_kit::TestAppContext) {
        use super::super::View;
        use nexus_workbench::attachment_upload::Outcome;

        let (workspace, cx) = workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.view = View::Chat;
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("copied by the person".into()));
            workspace.uploading = vec![super::Uploading {
                view: "thread-1".into(),
                text: "look at these logs".into(),
                draft: Draft {
                    files: vec![file(1, "big.log")],
                    ..Draft::default()
                },
                run: Arc::default(),
            }];
            workspace.upload_ended(0, Outcome::Failed, window, cx);

            assert!(!workspace.uploading());
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some("copied by the person"));
            // This fixture has no draft store, so the text goes to the one composer there is
            // (`unsent_tests.rs` covers the session's own draft).
            assert!(workspace.session_draft_owner("thread-1", cx).is_none());
            assert_eq!(workspace.composer.text.read(cx).value().as_str(), "look at these logs");
            assert_eq!(workspace.draft.files.len(), 1, "the file is kept too");
        });
    }

    /// A cloud start's files wait for its machine, so its upload can last as long as the start. Every send in the
    /// window said "Files are still sending" meanwhile.
    #[gpui_kit::test]
    fn an_upload_holds_only_its_own_session(cx: &mut gpui_kit::TestAppContext) {
        use super::super::View;

        let (workspace, cx) = workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.uploading = vec![super::Uploading {
                view: "thread-1".into(),
                text: "look at these logs".into(),
                draft: Draft::default(),
                run: Arc::default(),
            }];
            for (id, holds) in [("thread-1", true), ("thread-2", false)] {
                let view = crate::workspace::code_view::new_code_view(id.into(), window, cx);
                workspace.view = View::Code(view);
                assert_eq!(workspace.uploading(), holds, "{id}");
            }
            workspace.view = View::NewCode;
            assert!(!workspace.uploading(), "a new session starts");
        });
    }

    /// A new local session whose start fails before its files go up (the worktree's bases) ends the
    /// upload with it. It stayed "sending" for good, and every later send said "Files are still sending".
    #[gpui_kit::test]
    fn a_start_that_fails_before_its_upload_ends_the_upload(cx: &mut gpui_kit::TestAppContext) {
        use super::super::View;
        use crate::code_run::CodeEvent;

        let (workspace, cx) = workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            let draft = Draft {
                files: vec![file(1, "big.log")],
                upload: Some(Arc::default()),
                ..Draft::default()
            };
            let new = workspace.new_session("project".into(), "start here".into(), draft.clone());
            let view = crate::workspace::code_view::pending_code_view(new, window, cx);
            let id = view.id.clone();
            workspace.view = View::Code(view);
            workspace.uploading = vec![super::Uploading {
                view: id.clone(),
                text: "start here".into(),
                draft,
                run: Arc::default(),
            }];
            workspace.code_form.starting = Some(id.clone());
            workspace.on_code_events(
                vec![CodeEvent::StartFailed {
                    draft: id,
                    error: "no worktree bases".into(),
                }],
                window,
                cx,
            );

            assert!(
                !workspace.uploading(),
                "a later send is not told files are still sending"
            );
            let View::Code(view) = &workspace.view else {
                panic!("the start's view stays open");
            };
            let pending = view.pending.as_ref().expect("the start shows as failed");
            assert!(pending.failed.is_some());
            assert_eq!(pending.new.attachments.files.len(), 1, "Try again still holds the file");
        });
    }
}
