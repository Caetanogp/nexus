//! A file's card, the same in the composer, in a message being edited and in a sent message (Nexus page "Desktop: file
//! attachment flow"): a tile with the file's kind ("PDF") or an image's thumbnail, the name, and a line under it (its
//! kind, with its size in the composer, or how much has gone up). The composer adds its ✕; a sent message's card adds
//! its ⋯ and opens the file (`sent_files.rs`).
//!
//! A sent message's files are read back from its text (`attached_files.rs`): the agent still gets their paths, and the
//! person sees cards.

use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, ElementId, ObjectFit, SharedString, Stateful, div, img, px, relative};

use nexus_desktop_ui::format;
use nexus_desktop_ui::palette::Palette;

/// A card's width: a long name truncates, so cards line up in rows.
pub const WIDTH: f32 = 232.;
/// The tile's side: the kind's label or an image's thumbnail.
const TILE: f32 = 32.;

/// What one card shows.
pub struct FileCard {
    pub id: ElementId,
    pub name: SharedString,
    /// The kind's short label, on the tile when there is no thumbnail ("PDF").
    pub label: SharedString,
    /// The line under the name.
    pub detail: SharedString,
    pub thumbnail: Option<Arc<gpui_kit::Image>>,
    /// How much has gone up, 0 to 1, while the file goes up in pieces: a 2 px bar along the card's foot.
    pub progress: Option<f32>,
}

/// One card. `trailing` goes at its end (the composer's ✕).
pub fn file_card(card: FileCard, trailing: Option<AnyElement>, palette: Palette) -> Stateful<Div> {
    let tile = match card.thumbnail {
        Some(thumbnail) => img(thumbnail)
            .flex_none()
            .size(px(TILE))
            .rounded(px(6.))
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => div()
            .flex_none()
            .size(px(TILE))
            .rounded(px(6.))
            .bg(palette.hover)
            .flex()
            .items_center()
            .justify_center()
            .font_family(nexus_desktop_ui::tokens::CODE_FONT)
            .text_size(px(10.))
            .text_color(palette.muted)
            .child(card.label)
            .into_any_element(),
    };
    h_flex()
        .id(card.id)
        .debug_selector(|| "file-card".into())
        .relative()
        .flex_none()
        .w(px(WIDTH))
        .p(px(6.))
        .pr(px(if trailing.is_some() { 4. } else { 10. }))
        .gap(px(10.))
        .rounded(px(nexus_desktop_ui::tokens::radius::CARD))
        .bg(palette.selected)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .child(tile)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(palette.foreground)
                        .child(nexus_desktop_ui::tooltip::truncated("file-card-name", card.name)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(palette.faint)
                        .child(card.detail),
                ),
        )
        .children(trailing)
        .when_some(card.progress, |row, share| {
            row.child(
                div()
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .bottom_0()
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(palette.hover)
                    .overflow_hidden()
                    .child(div().h_full().w(relative(share)).bg(palette.muted)),
            )
        })
}

/// "PDF · 1.2 MB": the kind's word and the size.
pub fn detail(word: &str, bytes: usize) -> String {
    format!("{word} · {}", format::attachment_size(bytes))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_card_word_has_a_translation() {
        let words = [
            "Open in Workbench",
            "Open in default app",
            "Show in folder",
            "Copy path",
            "More actions",
            "Uploading",
            "Images, CSV, JSON, text and Excel files",
            "Up to {count} files · {size} each",
            "Word",
            "Spreadsheet",
            "Slides",
            "Text",
            "Data",
            "Archive",
            "Image",
            "Video",
            "Audio",
            "Code",
            "File",
        ];
        for word in words {
            for (code, _, _) in nexus_desktop_ui::i18n::LANGUAGES {
                assert!(nexus_desktop_ui::i18n::has_translation(code, word), "{code}: {word}");
            }
        }
    }
}
