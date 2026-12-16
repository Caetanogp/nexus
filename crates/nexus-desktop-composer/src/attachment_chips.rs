//! The attachments' chips in a composer and on a sent message: a file's card, an image's thumbnail, a referenced
//! artifact's chip. The session composer, a message's editor and the side chat draw them.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_services::artifact_refs::ArtifactRef;
use nexus_desktop_services::attachments::Draft;
use nexus_desktop_services::library::Kind;
use nexus_desktop_ui::format;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

use crate::artifact_chip_menu::{ArtifactActions, OpenArtifact, SentArtifactChip};

/// What a chip's button does with its attachment's id: remove it, or cancel its upload.
pub type OnChip = Rc<dyn Fn(u64, &mut Window, &mut App)>;
/// What a click on an image's chip does with its place among the draft's images: show it full size.
pub type OnImage = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Attachment cards (`file_card.rs`): an image's thumbnail or the file's kind ("PDF") on a tile, the name, the kind and
/// size, and a remove button when `on_remove` is given (the composer's, not a sent question's). While the draft's files
/// go up in pieces (`Draft::upload`), such a file's card says how much has gone, with a 2 px bar along its foot, and
/// its ✕ calls `on_cancel`. A click on an image's card calls `on_open` with its place among the draft's images, to show
/// it full size (`image_viewer.rs`).
pub fn attachment_chips(
    id: impl Into<SharedString>,
    draft: &Draft,
    palette: Palette,
    on_remove: Option<OnChip>,
    on_cancel: Option<OnChip>,
    on_open: Option<OnImage>,
) -> Div {
    artifact_chips(id, draft, palette, on_remove, on_cancel, on_open, None)
}

/// [`attachment_chips`], and a referenced artifact's chip (`artifact_refs.rs`): its kind's icon, its title and the
/// version it was added at, with a hairline ring that sets it apart from a file. A click calls `on_artifact`'s open, to
/// open it beside the chat; a sent message's chip also has a ⋯ menu when `on_artifact` gives one
/// (`artifact_chip_menu.rs`). In the composer (`on_remove` given) a new chip slides 8 px in from the right as it fades
/// in (brand v5's attaching motion, 200 ms); a sent message's chips load still.
pub fn artifact_chips(
    id: impl Into<SharedString>,
    draft: &Draft,
    palette: Palette,
    on_remove: Option<OnChip>,
    on_cancel: Option<OnChip>,
    on_open: Option<OnImage>,
    on_artifact: Option<ArtifactActions>,
) -> Div {
    let id: SharedString = id.into();
    let images = draft.images.len();
    let arriving = on_remove.is_some();
    h_flex()
        .flex_wrap()
        .gap(px(6.))
        .children(draft.all().enumerate().map(|(index, attachment)| {
            if let Some(reference) = attachment.artifact.clone() {
                let open = on_artifact.as_ref().map(|actions| actions.open.clone());
                // A sent chip has the ⋯ menu; the composer's keeps its ✕.
                if let Some(menu) = on_artifact.as_ref().and_then(|actions| actions.menu.clone())
                    && on_remove.is_none()
                {
                    let (chip_id, attachment_id, chip_ref) = (id.clone(), attachment.id, reference.clone());
                    return SentArtifactChip {
                        key: format!("{id}-artifact-{attachment_id}").into(),
                        reference,
                        palette,
                        menu,
                        chip: Box::new(move |slot| {
                            artifact_chip(&chip_id, attachment_id, &chip_ref, palette, None, open, Some(slot))
                        }),
                    }
                    .into_any_element();
                }
                let chip = artifact_chip(&id, attachment.id, &reference, palette, on_remove.clone(), open, None);
                return if arriving {
                    chip.with_animation(
                        ElementId::NamedInteger("artifact-arrive".into(), attachment.id),
                        Animation::new(motion::UI_LONG).with_easing(motion::ease_out),
                        |chip, t| chip.opacity(t).left(px(8. * (1. - t))),
                    )
                    .into_any_element()
                } else {
                    chip.into_any_element()
                };
            }
            let attachment_id = attachment.id;
            let open = on_open.clone().filter(|_| index < images);
            let share = draft.upload.as_ref().and_then(|run| run.share(attachment_id));
            // A file going up in pieces cancels its send; any other card removes itself, or has no button while a send runs.
            let action = match share {
                Some(_) => on_cancel
                    .clone()
                    .map(|on_cancel| ("cancel-attachment", tr("Cancel"), on_cancel)),
                None => on_remove
                    .clone()
                    .map(|on_remove| ("remove-attachment", tr("Remove"), on_remove)),
            };
            let button = action.map(|(button, label, action)| {
                div()
                    .id(ElementId::NamedInteger(button.into(), attachment_id))
                    .size(px(20.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .on_click(move |_, window, cx| action(attachment_id, window, cx))
                    .child(Icon::new(Lucide::X).size(px(12.)))
                    .into_any_element()
            });
            let kind = nexus_desktop_models::attached_files::kind(&attachment.name);
            let word = if attachment.media_type.is_some() {
                tr("Image")
            } else {
                tr(kind.word)
            };
            let detail: SharedString = match share {
                Some(share) => format!("{} · {}%", tr("Uploading"), format::percent_floor(share)).into(),
                None => crate::file_card::detail(&word, attachment.size()).into(),
            };
            let card = crate::file_card::file_card(
                crate::file_card::FileCard {
                    id: ElementId::NamedInteger(id.clone(), attachment_id),
                    name: attachment.name.clone().into(),
                    label: kind.label.into(),
                    detail,
                    thumbnail: attachment.thumbnail.clone(),
                    progress: share,
                },
                button,
                palette,
            )
            .when_some(open, |card, open| {
                card.cursor_pointer()
                    .tooltip(|window, cx| Tooltip::new(tr("Open full size")).build(window, cx))
                    .on_click(move |_, window, cx| open(index, window, cx))
            });
            // A card dropped in the composer slides in as an artifact's chip does; a sent message's loads still.
            if arriving {
                card.with_animation(
                    ElementId::NamedInteger("file-arrive".into(), attachment_id),
                    Animation::new(motion::UI_LONG).with_easing(motion::ease_out),
                    |card, t| card.opacity(t).left(px(8. * (1. - t))),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            }
        }))
}

/// One referenced artifact's chip ([`artifact_chips`]). `slot` is a sent chip's end, its version with the ⋯ over it
/// (`artifact_chip_menu.rs`); without it the version sits after the title.
fn artifact_chip(
    id: &SharedString,
    attachment_id: u64,
    reference: &Arc<ArtifactRef>,
    palette: Palette,
    on_remove: Option<OnChip>,
    on_artifact: Option<OpenArtifact>,
    slot: Option<AnyElement>,
) -> Stateful<Div> {
    let tip: SharedString = format!("{} · {}", reference.kind, reference.version_label()).into();
    let has_slot = slot.is_some();
    h_flex()
        .id(ElementId::NamedInteger(format!("{id}-artifact").into(), attachment_id))
        .debug_selector(|| "artifact-chip".into())
        .relative()
        .h(px(26.))
        .max_w(px(280.))
        .pl(px(8.))
        .pr(px(if on_remove.is_some() || has_slot { 4. } else { 8. }))
        .gap(px(6.))
        .rounded(px(6.))
        .bg(palette.selected)
        .border_1()
        .border_color(palette.border)
        .text_size(px(12.))
        // A sent chip answers the pointer as a row does: the hover fill over its own.
        .when(has_slot, |chip| {
            chip.hover(move |style| style.bg(palette.selected.blend(palette.hover)))
        })
        .child(
            h_flex()
                .id(ElementId::NamedInteger("open-artifact".into(), attachment_id))
                .h_full()
                .min_w(px(0.))
                .gap(px(6.))
                .child(
                    Icon::new(kind_icon(reference.kind()))
                        .size(px(14.))
                        .text_color(palette.foreground),
                )
                .child(div().min_w(px(0.)).truncate().child(reference.title.clone()))
                .when(!has_slot, |name| {
                    name.child(
                        div()
                            .flex_none()
                            .text_color(palette.muted)
                            .child(reference.version_label()),
                    )
                })
                .when_some(on_artifact, |name, open| {
                    let reference = reference.clone();
                    name.cursor_pointer()
                        .tooltip(move |window, cx| {
                            Tooltip::new(tr("Open · {name}").replace("{name}", &tip)).build(window, cx)
                        })
                        .on_click(move |_, window, cx| open((*reference).clone(), window, cx))
                }),
        )
        .children(slot)
        .when_some(on_remove, |chip, remove| {
            chip.child(
                div()
                    .id(ElementId::NamedInteger("remove-artifact".into(), attachment_id))
                    .size(px(18.))
                    .flex_none()
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                    .tooltip(|window, cx| Tooltip::new(tr("Remove")).build(window, cx))
                    .on_click(move |_, window, cx| remove(attachment_id, window, cx))
                    .child(Icon::new(Lucide::X).size(px(12.))),
            )
        })
}

/// A Library kind's icon, as the Library's rows draw it (`ROW_ICON`).
pub fn kind_icon(kind: Kind) -> Lucide {
    match kind {
        Kind::Chat => Lucide::MessageSquare,
        Kind::Doc => Lucide::FileText,
        Kind::Sheet => Lucide::Table,
        Kind::Board => Lucide::LayoutDashboard,
        Kind::Site | Kind::All => Lucide::AppWindow,
    }
}
