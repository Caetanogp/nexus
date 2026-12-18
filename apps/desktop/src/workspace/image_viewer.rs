//! Full-size images, as the Nexus app shows them (`Viewer` in `ui/src/components/nexus-ui/chat/images.tsx`): click an
//! image chip in the composer, or an image sent in the chat, and it opens over the window as large as fits. A bar under
//! it gives its name, "2 of 3", its size in pixels and bytes, and Previous, Next, Download, Copy and Close. ← → step
//! through the images it opened among; Esc, Close or a click outside the image closes it.
//!
//! Download opens the system's save dialog in the Downloads folder with the image's name, as the app's other downloads
//! do, and writes the image where the person picks. A failed write is logged.
//!
//! Copy puts the image itself on the clipboard. Its icon turns to a check and its tooltip says "Copied" for
//! `COPIED_FOR`, as a message's Copy does.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::glass::FloatingGround;
use super::{COPIED_FOR, Workspace};
use crate::attachments::{self, Attachment};
use crate::motion;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;

/// The share of the window the image may take, across and down; the bar sits under it.
const ACROSS: f32 = 0.9;
const DOWN: f32 = 0.8;
/// The bar under the image.
const BAR: f32 = 44.;
const BAR_RADIUS: f32 = 10.;

/// One image, ready to draw full size.
struct Shown {
    /// What Download saves: the image's own bytes and name.
    attachment: Attachment,
    name: String,
    detail: String,
    image: Arc<gpui_kit::Image>,
    /// Its size in pixels, when it could be read.
    pixels: Option<(u32, u32)>,
}

/// The open viewer: the images it opened among, and which shows.
pub(super) struct ImageViewer {
    images: Vec<Shown>,
    index: usize,
    /// The image Copy put on the clipboard last: its Copy shows a check until `copied_reset` clears it.
    copied: Option<usize>,
    copied_reset: Option<Task<()>>,
}

impl ImageViewer {
    fn new(images: Vec<Shown>, index: usize) -> Self {
        ImageViewer {
            images,
            index,
            copied: None,
            copied_reset: None,
        }
    }

    /// A viewer with no images, for the overlay tests.
    #[cfg(test)]
    pub(super) fn sample() -> Self {
        ImageViewer::new(Vec::new(), 0)
    }

    /// Whether the image shown has its check on Copy.
    #[cfg(test)]
    pub(super) fn shows_copied(&self) -> bool {
        self.copied == Some(self.index)
    }
}

/// The index `by` steps from `index` among `len` images, round the ends (`step` in `images.tsx`).
fn step(index: usize, by: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (index as isize + by).rem_euclid(len as isize) as usize
}

/// `width` × `height` drawn as large as fits in `room`, never larger than it is.
fn fit(width: f32, height: f32, room: (f32, f32)) -> (f32, f32) {
    if width <= 0. || height <= 0. {
        return room;
    }
    let scale = (room.0 / width).min(room.1 / height).min(1.);
    (width * scale, height * scale)
}

/// The bar's box, as wide as the image and at least 320 px. It floats over the chat, so it lies on the floating ground:
/// glass under the floating tier on a see-through window, so the text behind it blurs instead of reading through.
fn bar_box(width: f32, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id("image-viewer-bar")
        .relative()
        .h(px(BAR))
        .w(px(width.max(320.)))
        .px(px(12.))
        .gap(px(8.))
        .rounded(px(BAR_RADIUS))
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.))
        .floating_ground(BAR_RADIUS, palette.pop, true, &palette)
}

impl Workspace {
    /// Open image `index` of `images` full size. Files that are not images are left out.
    pub(super) fn open_image(&mut self, images: &[Attachment], index: usize, cx: &mut Context<Self>) {
        let mut at = 0;
        let mut shown = Vec::new();
        for (position, attachment) in images.iter().enumerate() {
            let Some(full) = attachments::full_size(attachment) else {
                continue;
            };
            if position == index {
                at = shown.len();
            }
            shown.push(Shown {
                attachment: attachment.clone(),
                name: attachment.name.clone(),
                detail: attachments::image_detail(full.pixels, attachment.size()),
                image: full.image,
                pixels: full.pixels,
            });
        }
        if shown.is_empty() {
            return;
        }
        self.open_overlay(Overlay::ImageViewer(ImageViewer::new(shown, at)));
        cx.notify();
    }

    pub(super) fn close_image(&mut self, cx: &mut Context<Self>) {
        self.overlay.close_image_viewer();
        cx.notify();
    }

    fn step_image(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(viewer) = self.overlay.image_viewer_mut() {
            viewer.index = step(viewer.index, by, viewer.images.len());
            cx.notify();
        }
    }

    /// Ask where to save the image shown, with the system's save dialog opened in Downloads, then write it there.
    fn download_image(&self, cx: &mut Context<Self>) {
        let Some(shown) = self
            .overlay
            .image_viewer()
            .as_ref()
            .and_then(|viewer| viewer.images.get(viewer.index))
        else {
            return;
        };
        let bytes = shown.attachment.bytes.clone();
        let picked = cx.prompt_for_new_path(
            &attachments::downloads_dir(),
            Some(&attachments::save_name(&shown.attachment)),
        );
        cx.spawn(async move |_, cx| {
            let path = match picked.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    eprintln!("nexus-desktop-gpui: download dialog: {error}");
                    return;
                }
            };
            let written = cx
                .background_spawn(async move { std::fs::write(&path, bytes.as_slice()).map_err(|error| (path, error)) })
                .await;
            if let Err((path, error)) = written {
                log::warn!("download {}: {error}", path.display());
            }
        })
        .detach();
    }

    /// Put the image shown on the clipboard, and show a check on Copy for `COPIED_FOR`.
    fn copy_image(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = self.overlay.image_viewer_mut() else {
            return;
        };
        let index = viewer.index;
        let Some(shown) = viewer.images.get(index) else {
            return;
        };
        crate::ui::clipboard::write_image(&shown.image, cx);
        viewer.copied = Some(index);
        viewer.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let cleared = this.update(cx, |this, cx| {
                if let Some(viewer) = this.overlay.image_viewer_mut()
                    && viewer.copied == Some(index)
                {
                    viewer.copied = None;
                    cx.notify();
                }
            });
            if let Err(error) = cleared {
                log::debug!("image viewer copy reset: {error}");
            }
        }));
        cx.notify();
    }

    /// Esc closes the viewer and ← → step; it takes every other key too, as a dialog does. False when it is closed.
    pub(super) fn image_viewer_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.overlay.image_viewer().is_none() {
            return false;
        }
        match key {
            "escape" => self.close_image(cx),
            "left" => self.step_image(-1, cx),
            "right" => self.step_image(1, cx),
            _ => {}
        }
        true
    }

    pub(super) fn render_image_viewer(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewer = self.overlay.image_viewer()?;
        let shown = viewer.images.get(viewer.index)?;
        let many = viewer.images.len() > 1;
        let viewport = window.viewport_size();
        let room = (
            f32::from(viewport.width) * ACROSS,
            f32::from(viewport.height) * DOWN - BAR,
        );
        let (width, height) = shown
            .pixels
            .map_or(room, |(width, height)| fit(width as f32, height as f32, room));
        let button = |id: &'static str, icon: Lucide, label: &'static str| {
            div()
                .id(id)
                .size(px(28.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                .aria_label(label)
                .child(Icon::new(icon).size(px(16.)))
        };
        let detail = if many {
            format!("{} of {} · {}", viewer.index + 1, viewer.images.len(), shown.detail)
        } else {
            shown.detail.clone()
        };
        let bar = bar_box(width, palette)
            // A click on the bar is not a click outside.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().min_w(px(0.)).truncate().child(shown.name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(palette.muted)
                    .child(detail),
            )
            .when(many, |bar| {
                bar.child(
                    button("image-previous", Lucide::ChevronLeft, "Previous")
                        .on_click(cx.listener(|this, _, _, cx| this.step_image(-1, cx))),
                )
                .child(
                    button("image-next", Lucide::ChevronRight, "Next")
                        .on_click(cx.listener(|this, _, _, cx| this.step_image(1, cx))),
                )
            })
            .child(
                button("image-download", Lucide::Download, "Download")
                    .tip_icon("Download")
                    .on_click(cx.listener(|this, _, _, cx| this.download_image(cx))),
            )
            .child({
                let (icon, tip) = if viewer.copied == Some(viewer.index) {
                    (Lucide::Check, "Copied")
                } else {
                    (Lucide::Copy, "Copy")
                };
                button("image-copy", icon, "Copy")
                    .tip_icon(tip)
                    .debug_selector(|| "image-copy".into())
                    .on_click(cx.listener(|this, _, _, cx| this.copy_image(cx)))
            })
            .child(
                button("image-close", Lucide::X, "Close").on_click(cx.listener(|this, _, _, cx| this.close_image(cx))),
            );
        let image = div()
            .id("image-viewer-stage")
            .w(px(width))
            .h(px(height))
            // A click on the image is not a click outside.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(img(shown.image.clone()).size_full().object_fit(ObjectFit::Contain));
        Some(
            div()
                .id("image-viewer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(palette.scrim)
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_image(cx)))
                .child(
                    v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(image)
                        .child(bar),
                )
                .with_animation(
                    "image-viewer-in",
                    Animation::new(motion::UI).with_easing(motion::ease_out),
                    |overlay, delta| overlay.opacity(delta),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{bar_box, fit, step};
    use crate::frost::Transparency;
    use crate::palette::Palette;
    use gpui_kit::prelude::*;
    use gpui_kit::{Context, IntoElement, Render, TestAppContext, Window, div, px};

    struct Bar {
        palette: Palette,
    }

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .p(px(20.))
                .child(bar_box(400., self.palette).debug_selector(|| "bar".into()))
        }
    }

    /// The bar floats over the chat: on a see-through window it lies on glass, so the text behind it blurs instead of
    /// reading through. On an opaque window its fill is solid.
    #[gpui_kit::test]
    fn the_bar_lies_on_glass_only_on_a_see_through_window(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for dark in [false, true] {
            for (palette, glass) in [
                (Palette::solid_for(dark), false),
                (Palette::solid_for(dark).frosted(Transparency::Frost), true),
                (Palette::solid_for(dark).frosted(Transparency::Glass), true),
            ] {
                let (_, cx) = cx.add_window_view(|_, _| Bar { palette });
                cx.run_until_parked();
                let bar = cx.debug_bounds("bar").expect("the bar is drawn");
                let ground = cx.debug_bounds("floating-glass");
                assert_eq!(ground.is_some(), glass, "dark {dark}, glass {glass}");
                if let Some(ground) = ground {
                    assert_eq!(ground, bar, "the glass covers the whole bar");
                }
            }
        }
    }

    #[test]
    fn stepping_goes_round_the_ends() {
        assert_eq!(step(0, -1, 3), 2);
        assert_eq!(step(2, 1, 3), 0);
        assert_eq!(step(1, 1, 3), 2);
        assert_eq!(step(0, 1, 1), 0);
        assert_eq!(step(0, 1, 0), 0);
    }

    #[test]
    fn an_image_fits_the_room_and_is_never_drawn_larger() {
        assert_eq!(fit(4000., 2000., (1000., 800.)), (1000., 500.));
        assert_eq!(fit(1000., 4000., (1000., 800.)), (200., 800.));
        assert_eq!(fit(300., 200., (1000., 800.)), (300., 200.));
        assert_eq!(fit(0., 0., (1000., 800.)), (1000., 800.));
    }
}
