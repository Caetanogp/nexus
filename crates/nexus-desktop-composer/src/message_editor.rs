//! The editor in a sent message's place, shared by a session (`code_view.rs`), a side chat
//! (`side_chat/edit_view.rs`) and a Gateway chat (`chat_rewind.rs`): the composer's own field where the message was, its keys, and the line under it that says
//! what Send replaces. While it is open, the turns that Send replaces dim under that line. Its mic is the composer's,
//! and the window's one dictation (`mic.rs`) writes at its caret.
//!
//! The message's attachments show in the field as the composer's own chips (`composer::attachment_chips`): × removes
//! one, and the + at the start of the row, a paste or a drop adds more, as the composer's attach does
//! (`attachments::take`, `prepare`, `merge`). They are the edit's own draft ([`EditAttachments`]), so Cancel leaves
//! the message and the composer as they were.
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, PathPromptOptions, SharedString, Stateful, Window, div, px,
    relative,
};
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_services::attachments::{self, Draft, Incoming, Target};
use nexus_desktop_sessions::runs::Runs;
use nexus_desktop_ui::composer_parts as composer;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens;
use serde_json::{Value, json};

/// How far the turns after an edited message fade while the editor is open: still readable, plainly set aside.
pub const REPLACED_OPACITY: f32 = 0.4;

/// The attachments of a message being edited: a draft of the edit's own, held apart from the composer's.
pub struct EditAttachments {
    pub draft: Draft,
    /// Attaches still being read and prepared. Send waits for them, as the composer's does.
    pub attaching: usize,
    /// Why an attach left a file out.
    pub problem: Option<SharedString>,
    /// What the message goes to: a chat takes images and data files only (`attachments::take`).
    target: Target,
    /// This edit, so an attach that ends after the editor closed or moved to another message lands nowhere.
    edit: u64,
}

impl EditAttachments {
    pub fn new(draft: Draft, target: Target) -> EditAttachments {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        EditAttachments {
            draft,
            attaching: 0,
            problem: None,
            target,
            edit: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// How many attachments Send sends.
    pub fn count(&self) -> usize {
        self.draft.all().count()
    }

    /// The chips in the field, the + that starts the row, and what a paste in the field attaches, for the edit that
    /// `slot` finds in view `V`.
    pub fn parts<V: 'static>(&self, slot: Slot<V>, palette: Palette, cx: &Context<V>) -> AttachmentParts {
        let view = cx.weak_entity();
        let remove: Remove = {
            let view = view.clone();
            Rc::new(move |id, _, cx| {
                let removed = view.update(cx, |this, cx| {
                    if let Some(held) = slot(this) {
                        held.draft.remove(id);
                        held.problem = None;
                        cx.notify();
                    }
                });
                if removed.is_err() {
                    log::debug!("an attachment's × outlived its editor");
                }
            })
        };
        let chips = (!self.draft.is_empty()).then(|| {
            crate::attachment_chips::attachment_chips("edit-attachment", &self.draft, palette, Some(remove), None, None)
        });
        let add = {
            let view = view.clone();
            composer::attach_ring("edit-attach", false, palette)
                .tooltip(|window, cx| Tooltip::new("Attach images or files").build(window, cx))
                .on_click(move |_, _, cx| pick(view.clone(), slot, cx))
                .into_any_element()
        };
        let paste = Rc::new(move |item: &ClipboardItem, _: &mut Window, cx: &mut App| {
            let pasted = attachments::pasted(item);
            if !pasted.files.is_empty() {
                let attached = view.update(cx, |this, cx| attach(this, pasted.files, slot, cx));
                if attached.is_err() {
                    log::debug!("a paste outlived its editor");
                }
            }
            pasted.take
        });
        AttachmentParts {
            chips: chips.map(IntoElement::into_any_element),
            add,
            paste,
            problem: self.problem.clone(),
        }
    }
}

/// Where a view holds its open edit's attachments, if it has one.
pub type Slot<V> = fn(&mut V) -> Option<&mut EditAttachments>;

/// A chip's ×: removes attachment `id` from the edit.
type Remove = Rc<dyn Fn(u64, &mut Window, &mut App)>;
/// A paste in the field: attaches its files and says whether it took the paste from the field.
type Paste = Rc<dyn Fn(&ClipboardItem, &mut Window, &mut App) -> bool>;

/// What [`render`] shows of the message's attachments ([`EditAttachments::parts`]).
pub struct AttachmentParts {
    chips: Option<AnyElement>,
    add: AnyElement,
    paste: Paste,
    problem: Option<SharedString>,
}

/// Whether the editor may send: some text or an attachment (`chat_rewind::can_send_edit`), no attach still being read,
/// and no send under way.
pub fn can_send(text: &str, attachments: usize, attaching: usize, busy: bool) -> bool {
    attaching == 0 && nexus_desktop_core::chat_rewind::can_send_edit(text, attachments, busy)
}

/// Read and prepare `files` off the UI thread, as the composer's attach does, then add what fits to the edit `slot`
/// finds in `view` and say what did not. An attach that ends after its edit closed is dropped.
pub fn attach<V: 'static>(view: &mut V, files: Vec<Incoming>, slot: Slot<V>, cx: &mut Context<V>) {
    let Some(held) = slot(view) else {
        return;
    };
    if files.is_empty() {
        return;
    }
    let (taken, after, folders) = attachments::take(held.target, files);
    held.attaching += 1;
    let edit = held.edit;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let mut prepared = cx
            .background_executor()
            .spawn(async move { attachments::prepare(taken) })
            .await;
        prepared.errors.extend(folders);
        let landed = this.update(cx, |this, cx| {
            if let Some(held) = slot(this).filter(|held| held.edit == edit) {
                held.attaching -= 1;
                held.problem = attachments::merge(&mut held.draft, prepared).or(after).map(Into::into);
                cx.notify();
            }
        });
        if landed.is_err() {
            log::debug!("an attach outlived its editor");
        }
    })
    .detach();
}

/// The + button's file picker, as the composer's "Attach images or files".
fn pick<V: 'static>(view: gpui_kit::WeakEntity<V>, slot: Slot<V>, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = picked.await {
            let files = paths.iter().map(|path| attachments::from_path(path)).collect();
            if view.update(cx, |this, cx| attach(this, files, slot, cx)).is_err() {
                log::debug!("a file pick outlived its editor");
            }
        }
    })
    .detach();
}

/// Send an edited message to a Code session or a side chat once its rewind is done, as their composers send: images
/// whole, files through `nexus_workbench` (a large one in pieces first, `attachments::sendable_files`). Without files it
/// is the plain `wb_send`, so an older host takes it.
pub async fn send_edited(runs: Runs, thread: String, text: String, draft: Draft) -> Result<Value, String> {
    let images = attachments::session_images(&draft);
    if draft.files.is_empty() {
        return runs
            .call("wb_send", json!({"threadId": thread, "text": text, "images": images}))
            .await
            .unwrap_or_else(|_| Err("The edited message's answer was lost.".into()));
    }
    let files = upload_files(&runs, &thread, &draft).await?;
    runs.call(
        "wb_send_files",
        json!({"threadId": thread, "text": text, "images": images, "files": files}),
    )
    .await
    .unwrap_or_else(|_| Err("The edited message's answer was lost.".into()))
}

/// A draft's files as session `thread` takes them (`attachments::sendable_files`): a large one is uploaded in pieces
/// first. Shared by an edited message's send and a queued message's rewrite (`queued_edit.rs`).
pub async fn upload_files(
    runs: &Runs,
    thread: &str,
    draft: &Draft,
) -> Result<Vec<nexus_workbench::attachments::FileInput>, String> {
    attachments::sendable_files(
        thread,
        draft,
        |chunk| {
            let read = runs.call(
                "wb_attachment_chunk",
                serde_json::to_value(chunk).unwrap_or(Value::Null),
            );
            async move {
                read.await
                    .map_err(|_| "The upload answer was lost.".to_string())?
                    .and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()))
            }
        },
        |id| {
            let read = runs.call("wb_attachment_cancel", json!({"uploadId": id, "threadId": thread}));
            async move {
                read.await
                    .map_err(|_| "The upload cancellation was lost.".to_string())?
                    .map(drop)
            }
        },
    )
    .await
}

/// Rewrite queued message `seq` with `text` and what the edit attached: files uploaded as a sent message's are
/// (`upload_files`), then one `wb_queue_edit` that also lets the queue go.
pub async fn save_with(runs: Runs, thread: String, seq: i64, text: String, draft: Draft) -> Result<(), String> {
    let args = if draft.is_empty() {
        json!({"threadId": thread, "seq": seq, "text": text})
    } else {
        let images = attachments::session_images(&draft);
        let files = upload_files(&runs, &thread, &draft).await?;
        json!({"threadId": thread, "seq": seq, "text": text, "images": images, "files": files})
    };
    runs.call("wb_queue_edit", args)
        .await
        .unwrap_or_else(|_| Err("The rewrite's answer was lost. Read the queue before you try again.".into()))
        .map(drop)
}

/// How far the composer fades while a message is edited.
const QUIET_OPACITY: f32 = 0.55;

/// What Send replaces: the answers after message `seq` that are still in the conversation. A turn an earlier rewind
/// or revert took back is already set aside, so it does not count.
pub fn replies_after(blocks: &[Block], seq: i64) -> usize {
    blocks
        .iter()
        .filter(|block| matches!(block.inner(), Block::Turn { seq: at, reverted: false, .. } if *at > seq))
        .count()
}

/// The line between the editor and the turns it replaces.
pub fn replaced_label(replies: usize) -> String {
    let what = match replies {
        0 => "Send replaces everything below".to_string(),
        1 => "Send replaces the reply below".to_string(),
        n => format!("Send replaces the {n} replies below"),
    };
    format!("{what} · files, commands and pushes stay as they are")
}

/// Where an open editor is: open to type in, stopping the agent's turn before it sends (Stop and send), or sending.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Open,
    Stopping,
    Sending,
}

impl Phase {
    /// Whether the editor waits on a stop or a send, so its primary takes no second press.
    pub fn busy(self) -> bool {
        self != Phase::Open
    }

    /// Whether Cancel and Esc close the editor. A send under way finishes first; a stop does not hold the editor, and
    /// cancelling it leaves the turn stopped and the message as it was.
    pub fn cancellable(self) -> bool {
        self != Phase::Sending
    }
}

/// How often Stop and send looks whether the turn it stopped has ended.
pub const STOP_CHECK: Duration = Duration::from_millis(100);

/// How many looks Stop and send takes before it gives up on the turn ending: twenty seconds.
pub const STOP_CHECKS: u32 = 200;

/// What the editor says when the turn did not end after Stop and send.
pub const STOP_FAILED: &str = "The agent didn't stop. Your edit is still here, and nothing was replaced.";

/// The primary button's words: what pressing it does now. While the agent runs it stops the turn, then sends.
pub fn send_label(phase: Phase, running: bool, failed: bool) -> &'static str {
    match phase {
        Phase::Stopping => "Stopping…",
        Phase::Sending => "Sending…",
        Phase::Open if running => "Stop and send",
        Phase::Open if failed => "Try again",
        Phase::Open => "Send",
    }
}

/// The primary button. Send is filled, with its key. While the agent runs it is Stop and send: an outline with the
/// stop glyph, since it ends the agent's work first. It takes no press while a stop or send is under way, or while
/// there is nothing to send.
pub fn send_button(
    id: &'static str,
    phase: Phase,
    running: bool,
    failed: bool,
    empty: bool,
    palette: Palette,
) -> Stateful<Div> {
    let enabled = !phase.busy() && !empty;
    let label = send_label(phase, running, failed);
    if running || phase == Phase::Stopping {
        let stop = div().flex_none().size(px(8.)).rounded(px(1.5)).bg(palette.foreground);
        nexus_desktop_ui::card_buttons::answer_button_with(
            id,
            Some(stop.into_any_element()),
            label,
            false,
            enabled,
            palette,
        )
    } else {
        nexus_desktop_ui::card_buttons::answer_button(id, label, true, enabled, palette)
            .when(enabled, |button| button.child(enter_hint(palette)))
    }
}

/// Where the Esc cap sits while the agent runs: a still dot and why the primary stops the turn first.
fn still_replying(palette: Palette) -> Div {
    h_flex()
        .flex_none()
        .gap(px(8.))
        .items_center()
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(palette.muted)
        .child(div().size(px(6.)).rounded_full().bg(palette.muted))
        .child("The agent is still replying.")
}

/// A key's name, set in a small cap beside the button it presses.
fn key_hint(key: &'static str, palette: Palette) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_color(palette.border)
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(palette.faint)
        .child(key)
}

/// What Esc does in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escape {
    /// The editor dictates: Esc stops the dictation and keeps its words.
    StopDictation,
    /// Esc cancels the edit.
    Cancel,
}

/// Esc stops the editor's dictation first, and a second Esc cancels the edit.
pub fn escape(dictating: bool) -> Escape {
    if dictating {
        Escape::StopDictation
    } else {
        Escape::Cancel
    }
}

/// The editor's dictation, as the composer's (`mic_view.rs`): the mic, which grows into the listening pill, and
/// dictation's note while the editor dictates.
pub struct Dictation {
    pub mic: AnyElement,
    pub note: Option<AnyElement>,
}

/// A quiet line in the editor, over its buttons, with the link that may end it (dictation's).
pub fn note_line(note: SharedString, link: Option<AnyElement>, palette: Palette) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap(px(6.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(palette.muted)
        .child(note)
        .children(link)
        .into_any_element()
}

/// The editor: the message's text in the composer's field (its fill, ring and corners), the message's `attachments` as
/// chips under it, a quiet `note` (what stays with the message), dictation's note, why an attach left a file out, the
/// error a send met, and the row: the + that attaches, then the mic, Esc, `cancel` and `send`. While the agent is
/// `running`, the row says so after the + in place of the Esc cap. The caller wires the buttons and Esc, since each
/// view owns its own edit. Without `attachments` the field holds text only.
#[allow(clippy::too_many_arguments)]
pub fn render(
    input: &Entity<TextareaState>,
    attachments: Option<AttachmentParts>,
    note: Option<SharedString>,
    error: Option<SharedString>,
    dictation: Option<Dictation>,
    running: bool,
    cancel: impl IntoElement,
    send: impl IntoElement,
    palette: Palette,
) -> Div {
    let (mic, dictation_note) = match dictation {
        Some(Dictation { mic, note }) => (Some(mic), note),
        None => (None, None),
    };
    let (chips, add, paste, problem) = match attachments {
        Some(parts) => (parts.chips, Some(parts.add), Some(parts.paste), parts.problem),
        None => (None, None, None, None),
    };
    let field = Textarea::new(input).appearance(false);
    let field = match paste {
        Some(paste) => field.on_paste(move |item, window, cx| paste(item, window, cx)),
        None => field,
    };
    v_flex()
        .w(relative(0.8))
        .gap(px(8.))
        .p(px(tokens::COMPOSER_PADDING))
        .pl(px(14.))
        .rounded(px(tokens::radius::COMPOSER))
        .bg(composer::composer_fill(palette))
        .border_1()
        .border_color(composer::composer_ring(true, palette))
        .shadow(composer::composer_shadow(palette))
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(22.))
                // The field pads its own text; pulled out by that much, it lines up with the row under it.
                .mx(px(-10.))
                .child(field),
        )
        .children(chips)
        .when_some(note, |card, note| card.child(note_line(note, None, palette)))
        .children(dictation_note)
        .when_some(problem, |card, problem| {
            card.child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(palette.muted)
                    .child(problem),
            )
        })
        .when_some(error, |card, error| {
            card.child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(palette.destructive)
                    .child(error),
            )
        })
        .child(
            h_flex()
                .items_center()
                .gap(px(8.))
                .children(add)
                // The composer's mic and microphone menu, before the buttons; it grows into the pill while it listens.
                .map(|row| {
                    if running {
                        row.child(still_replying(palette)).child(div().flex_1()).children(mic)
                    } else {
                        row.child(div().flex_1()).children(mic).child(key_hint("esc", palette))
                    }
                })
                .child(cancel)
                .child(send),
        )
}

/// The Send button's key, inside it.
pub fn enter_hint(palette: Palette) -> Div {
    div()
        .text_size(px(11.))
        .text_color(palette.primary_foreground.opacity(0.55))
        .child("↵")
}

/// The composer while a message is edited: faded and out of reach, so the editor is the one place to type. Its draft
/// waits as it was.
pub fn quiet(composer: AnyElement) -> AnyElement {
    div()
        .id("composer-quiet")
        .relative()
        .w_full()
        .child(div().w_full().opacity(QUIET_OPACITY).child(composer))
        .child(div().absolute().inset_0().occlude())
        .tooltip(|window, cx| Tooltip::new("Finish or cancel the edit to write here").build(window, cx))
        .into_any_element()
}

/// The line under the editor: how many replies Send replaces, a hairline on each side.
pub fn replaced_line(replies: usize, palette: Palette) -> Div {
    let rule = || div().flex_1().h(px(tokens::HAIRLINE)).bg(palette.border);
    h_flex()
        .w_full()
        .gap(px(12.))
        .pt(px(6.))
        .items_center()
        .child(rule())
        .child(
            div()
                .flex_none()
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(replaced_label(replies)),
        )
        .child(rule())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_workbench::event::TurnStatus;

    fn user(seq: i64) -> Block {
        Block::User {
            seq,
            at: 0,
            text: "hi".into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn turn(seq: i64, reverted: bool) -> Block {
        Block::Turn {
            seq,
            at: 0,
            status: TurnStatus::Completed,
            duration_ms: 0,
            cost_usd: None,
            tokens: 0,
            model: None,
            agent: None,
            reverted,
        }
    }

    #[test]
    fn counts_the_answers_after_the_message_still_in_the_conversation() {
        let blocks = vec![
            user(1),
            turn(2, false),
            user(3),
            Block::Text("answer".into()),
            turn(4, false),
            user(5),
            turn(6, true),
            user(7),
            turn(8, false),
        ];
        assert_eq!(replies_after(&blocks, 3), 2);
        assert_eq!(replies_after(&blocks, 1), 3);
        assert_eq!(replies_after(&blocks, 7), 1);
        assert_eq!(replies_after(&blocks, 9), 0);
    }

    #[test]
    fn the_line_says_how_much_send_replaces() {
        assert_eq!(
            replaced_label(0),
            "Send replaces everything below · files, commands and pushes stay as they are"
        );
        assert!(replaced_label(1).starts_with("Send replaces the reply below ·"));
        assert!(replaced_label(4).starts_with("Send replaces the 4 replies below ·"));
    }

    #[test]
    fn esc_stops_dictation_before_it_cancels() {
        assert_eq!(escape(true), Escape::StopDictation);
        assert_eq!(escape(false), Escape::Cancel);
    }

    #[test]
    fn send_takes_text_or_an_attachment_once_every_attach_is_read() {
        assert!(can_send("new text", 0, 0, false));
        assert!(can_send("  ", 1, 0, false), "an image alone is a message");
        assert!(!can_send("  ", 0, 0, false), "every attachment removed and no text");
        assert!(!can_send("new text", 1, 1, false), "a file is still being read");
        assert!(!can_send("new text", 1, 0, true), "a send is under way");
    }

    #[test]
    fn an_edits_attachments_are_its_own() {
        let image = attachments::image_attachment("shot.png".into(), "image/png", std::sync::Arc::new(vec![1]));
        let id = image.id;
        let mut held = EditAttachments::new(
            Draft {
                images: vec![image],
                ..Draft::default()
            },
            Target::Code,
        );
        let other = EditAttachments::new(Draft::default(), Target::Code);
        assert_ne!(held.edit, other.edit, "a late attach cannot land in the next edit");
        assert_eq!(held.count(), 1);
        held.draft.remove(id);
        assert_eq!(held.count(), 0);
    }

    #[test]
    fn the_primary_says_what_it_does_now() {
        assert_eq!(send_label(Phase::Open, false, false), "Send");
        assert_eq!(send_label(Phase::Open, false, true), "Try again");
        assert_eq!(send_label(Phase::Sending, false, true), "Sending…");
    }

    #[test]
    fn while_the_agent_runs_the_primary_stops_it_first() {
        assert_eq!(send_label(Phase::Open, true, false), "Stop and send");
        // A failed stop or send leaves the turn running: the press still has to stop it first.
        assert_eq!(send_label(Phase::Open, true, true), "Stop and send");
        assert_eq!(send_label(Phase::Stopping, true, false), "Stopping…");
        // The turn ended, by the stop or on its own: the normal Send.
        assert_eq!(send_label(Phase::Open, false, false), "Send");
    }

    #[test]
    fn a_stop_does_not_hold_the_editor_but_a_send_does() {
        assert!(!Phase::Open.busy());
        assert!(Phase::Stopping.busy());
        assert!(Phase::Sending.busy());
        assert!(Phase::Open.cancellable());
        assert!(Phase::Stopping.cancellable());
        assert!(!Phase::Sending.cancellable());
    }
}
