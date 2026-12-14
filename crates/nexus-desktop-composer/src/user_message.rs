//! A message the person sent, as a transcript shows it in a session (`code_view.rs`) and a side chat: its images,
//! the files and artifacts it carried as cards and chips, then its text as a bubble at the column's right.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::{attached_files, stacked_replies};
use nexus_desktop_services::{artifact_refs, attachments};
use nexus_desktop_ui::message_text::MessageText;
use nexus_desktop_ui::palette::Palette;

/// What a sent message shows as its text: without the files list and the artifacts block the agent read
/// (`attached_files.rs`, `artifact_refs.rs`), which show as cards and chips. Copy copies this.
pub fn shown_text(text: &str) -> String {
    artifact_refs::split(&attached_files::split(text).0).0
}

/// The opening prompt and the stored message share the same image and bubble layout. The files it carried
/// (`attached_files.rs`) show as cards and the artifacts it referenced (`artifact_refs.rs`) as chips over the bubble,
/// not as the lists the agent read; `on_artifact` opens an artifact, and `on_file` a file in the Workbench.
pub fn user_prompt(
    text: String,
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    images: Option<AnyElement>,
    palette: Palette,
    on_artifact: Option<crate::artifact_chip_menu::ArtifactActions>,
    on_file: Option<crate::sent_files::OpenFile>,
) -> Div {
    // The files list is the text's end, after the artifacts block: it comes off first.
    let files_at = attached_files::block_start(&text);
    let (rest, files) = attached_files::split(&text);
    let (body, refs) = artifact_refs::split(&rest);
    let files = attached_files::without_artifact_sources(files, &refs);
    let cards = (!files.is_empty()).then(|| crate::sent_files::sent_files("code-sent", &files, palette, on_file));
    let chips = (!refs.is_empty()).then(|| {
        let mut draft = attachments::Draft::default();
        let _ = draft.add_artifacts(
            refs.into_iter()
                .map(|reference| attachments::Attachment::artifact(reference, None))
                .collect(),
        );
        h_flex()
            .w_full()
            .justify_end()
            .child(crate::attachment_chips::artifact_chips(
                "code-sent",
                &draft,
                palette,
                None,
                None,
                None,
                on_artifact,
            ))
    });
    // Find's marks hold only before the lists: they show as cards and chips, and text after them moved up.
    let end = artifact_refs::block_start(&rest).or(files_at).unwrap_or(text.len());
    let marks: Vec<_> = marks.into_iter().filter(|(range, _)| range.end <= end).collect();
    let text = body;
    // A message of images or files only has no bubble.
    let bubble = (!text.is_empty()).then(|| user_bubble(text, marks, palette));
    v_flex()
        .w_full()
        .items_end()
        .gap(px(8.))
        .children(images)
        .children(cards)
        .children(chips)
        .children(bubble)
}

/// A person's message as a bubble at the column's right (`.msg-user`: the bubble tone, 14/22).
/// `marks`: find's matches in the text (`code_find.rs`).
pub fn user_bubble(
    text: impl Into<SharedString>,
    marks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    palette: Palette,
) -> impl IntoElement {
    let text = text.into();
    let empty = text.is_empty();
    // A message that quotes passages (stacked replies, `stacked_replies.rs`) draws each quote muted behind a bar. A
    // search's marks index the whole text, so a marked message stays one run.
    let segments = stacked_replies::segments(&text);
    let quoted = marks.is_empty() && segments.iter().any(|(quote, _)| *quote);
    let body = if quoted {
        v_flex()
            .min_w(px(0.))
            .gap(px(4.))
            .children(segments.into_iter().enumerate().map(|(ix, (quote, part))| {
                let part = MessageText::new(("user-text", ix), part);
                if quote {
                    h_flex()
                        .items_stretch()
                        .gap(px(10.))
                        .text_color(palette.muted)
                        .child(
                            div()
                                .flex_none()
                                .w(px(2.))
                                .my(px(2.))
                                .rounded(px(1.))
                                .bg(palette.border),
                        )
                        .child(div().min_w(px(0.)).child(part))
                        .into_any_element()
                } else {
                    div().min_w(px(0.)).child(part).into_any_element()
                }
            }))
            .into_any_element()
    } else if marks.is_empty() {
        // A sent message's mentions read as the composer drew them: pills of a glyph and a label.
        let (shown, pills) = crate::mention::pills::display(&text);
        let glyphs = pills
            .iter()
            .map(|pill| {
                (
                    pill.glyph.clone(),
                    crate::mention::pills::shown_glyph(&pill.mentioned, palette),
                )
            })
            .collect();
        let ranges = pills.into_iter().map(|pill| pill.range).collect();
        div()
            .min_w(px(0.))
            .child(
                MessageText::new("user-text", shown)
                    .with_pills(ranges, palette.selected)
                    .with_pill_glyphs(glyphs),
            )
            .into_any_element()
    } else {
        div()
            .min_w(px(0.))
            .child(MessageText::new("user-text", text).with_highlights(marks))
            .into_any_element()
    };
    h_flex().w_full().justify_end().when(!empty, |row| {
        row.child(
            h_flex()
                .debug_selector(|| "user-bubble".into())
                .max_w(relative(0.8))
                .items_end()
                .gap(px(10.))
                .px(px(14.))
                .py(px(8.))
                .rounded(px(12.))
                .bg(palette.bubble)
                .text_size(px(14.))
                .line_height(px(22.))
                .child(body),
        )
    })
}
