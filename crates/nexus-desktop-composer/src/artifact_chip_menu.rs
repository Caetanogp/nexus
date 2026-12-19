//! A sent message's Artifact chip (`composer.rs` `artifact_chip`) and its ⋯ menu (Nexus page "Session: an attached
//! Artifact's More menu").
//!
//! A click on the chip opens the Artifact in the Workbench's Artifacts tab, at the version it was added at. While the
//! pointer is over the chip, or its menu is open, a ⋯ takes the version's place at the chip's end, on the fade a sent
//! file's ⋯ uses (`sent_files.rs`), so the chip keeps its width. The ⋯ and a right-click open the same menu: Open in
//! Workbench, then the Library's actions for the Artifact, less what ends access (Stop sharing, Delete), which stays
//! in the Library. Before the Library has read the Artifact, Open in browser and Copy link use the reference's own
//! link. The pointer resting on a chip reads the Library once, so the menu usually has its rows when it opens.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, SharedString, Window, div, px};

use crate::sent_files::{Shown, set_shown};
use nexus_desktop_services::artifact_refs::ArtifactRef;
use nexus_desktop_services::library::{Action, Row};
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip::ButtonTip as _;

/// Opens an artifact beside the chat, at the version it was added at.
pub type OpenArtifact = Rc<dyn Fn(ArtifactRef, &mut Window, &mut App)>;

/// Builds a chip's menu for its artifact. It runs when the menu opens, never while the chip draws.
pub type BuildMenu = Rc<dyn Fn(PopupMenu, &ArtifactRef, &mut Window, &mut App) -> PopupMenu>;

/// The ⋯'s side: the chip is 26 high, so it fits inside the ring with 3 px to spare.
pub const MORE: f32 = 18.;

/// What a chip does with its artifact. The composer's chip only opens it (its ✕ removes it); a sent message's chip
/// also has the ⋯ menu.
#[derive(Clone)]
pub struct ArtifactActions {
    pub open: OpenArtifact,
    pub menu: Option<ChipMenu>,
}

/// A sent chip's menu, and what the pointer resting on the chip does first.
#[derive(Clone)]
pub struct ChipMenu {
    pub build: BuildMenu,
    /// Reads the Library when it has not been read, so the menu has the Artifact's rows when it opens.
    pub warm: Rc<dyn Fn(&mut App)>,
}

impl ArtifactActions {
    pub fn open_only(open: OpenArtifact) -> Self {
        Self { open, menu: None }
    }
}

/// The Library's actions a chip's menu lists for `row`, after its own Open in Workbench: what the row allows, less
/// Open (the chip's row opens the attached version) and what ends access, in their groups' order.
pub fn chip_actions(row: &Row, admin: bool) -> Vec<Action> {
    const SKIP: [Action; 3] = [Action::Open, Action::Revoke, Action::Delete];
    let mut actions: Vec<Action> = row
        .actions(admin)
        .into_iter()
        .filter(|action| !SKIP.contains(action))
        .collect();
    actions.sort_by_key(|action| action.group());
    actions
}

/// A sent message's Artifact chip, with its ⋯. `chip` draws the chip around the slot it is given.
#[derive(gpui_kit::IntoElement)]
pub struct SentArtifactChip {
    pub key: SharedString,
    pub reference: Arc<ArtifactRef>,
    pub palette: Palette,
    pub menu: ChipMenu,
    pub chip: Box<dyn FnOnce(AnyElement) -> gpui_kit::Stateful<gpui_kit::Div>>,
}

impl RenderOnce for SentArtifactChip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            key,
            reference,
            palette,
            menu,
            chip,
        } = self;
        let shown = window.use_keyed_state(key.clone(), cx, |_, _| Shown::default());
        let visible = shown.read(cx).visible();
        let slot = version_slot(&key, &reference, palette, &menu, shown.clone(), visible);
        let (context, warm) = (menu.build.clone(), menu.warm.clone());
        chip(slot)
            .on_hover(move |hovered, _, cx| {
                if *hovered {
                    warm(cx);
                }
                set_shown(&shown, cx, |shown| shown.hovered = *hovered);
            })
            .context_menu(move |popup, window, cx| context(popup, &reference, window, cx))
            .into_any_element()
    }
}

/// The chip's end: its version, and the ⋯ over it. One fades out as the other fades in, so the chip keeps its width.
fn version_slot(
    key: &SharedString,
    reference: &Arc<ArtifactRef>,
    palette: Palette,
    menu: &ChipMenu,
    shown: Entity<Shown>,
    visible: bool,
) -> AnyElement {
    let label = tr("More actions");
    let (build, for_menu) = (menu.build.clone(), reference.clone());
    let button = Button::new(SharedString::from(format!("{key}:more")))
        .debug_selector(|| "artifact-chip-more".into())
        .icon(Lucide::Ellipsis)
        .ghost()
        .w(px(MORE))
        .h(px(MORE))
        .rounded(px(nexus_desktop_ui::tokens::radius::INLINE))
        .tip_icon(label)
        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |popup, window, cx| {
            build(popup, &for_menu, window, cx)
        })
        .on_open_change(move |open, _, cx| set_shown(&shown, cx, |shown| shown.menu = *open));
    let fade = if visible { 1. } else { 0. };
    div()
        .relative()
        .flex_none()
        .min_w(px(MORE))
        .h(px(MORE))
        .flex()
        .items_center()
        .justify_end()
        .child(motion::fade_to(
            div().text_color(palette.muted).child(reference.version_label()),
            SharedString::from(format!("{key}:version-fade")),
            1. - fade,
        ))
        .child(
            div().absolute().top_0().right_0().child(motion::fade_to(
                div()
                    .id(SharedString::from(format!("{key}:more-slot")))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(button),
                SharedString::from(format!("{key}:more-fade")),
                fade,
            )),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "artifact_chip_menu_tests.rs"]
mod tests;
