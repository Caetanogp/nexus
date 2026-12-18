//! A session's screenshots and videos in the Artifacts tab, under the same header as a page (`page_header.rs`). An
//! answer's media chip, its inline card, or a media row of the artifact switcher opens one here. Before, an image opened
//! in the lightbox over the whole window and a video left the app for the system player.
//!
//! ‹ 1 of 2 › and ← → step through the session's media only, in the switcher's order (newest first). Full view on an
//! image is the lightbox (`image_viewer.rs`); on a video it is the Artifacts tab maximized, as for a page. ⋯ holds Open
//! with default app and Download…. A video plays in the engine's own player, as Files plays one (`side/file_view.rs`).
//! The file is read off the UI thread (`code_media::load`), or taken from the transcript's inline card when it already
//! read it. The Workspace's side (opening, stepping, the keys) is in `page_panel.rs`, which owns the tab's content.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::inline_media::{self, MediaKind};

use super::artifact_switcher::SessionArtifact;
use super::{Workspace, bar_button};
use crate::code_media::{self, Media};
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use crate::web::WebView;

/// One image or video in the Artifacts tab: the path the answer wrote, what reading it gave, and the player once a
/// video is ready.
pub(super) struct ArtifactMedia {
    path: String,
    /// The session's media, in the switcher's order, when it opened: what the stepper counts and steps through.
    /// Read once here, not as the header draws, since it walks the session's blocks.
    siblings: Vec<String>,
    state: Media,
    player: Option<Entity<WebView>>,
    /// Where it is on this computer, for Open with default app and Download: found once, as it is read.
    file: Option<PathBuf>,
}

impl ArtifactMedia {
    /// `path`, not read yet, among `siblings`.
    pub(super) fn new(path: &str, siblings: Vec<String>) -> Self {
        Self {
            path: path.to_string(),
            siblings,
            state: Media::Loading,
            player: None,
            file: None,
        }
    }

    pub(super) fn path(&self) -> &str {
        &self.path
    }

    pub(super) fn kind(&self) -> MediaKind {
        kind_of(&self.path)
    }

    /// What reading it gave, the video's player when it has one, and where the file is on this computer. A read
    /// video without a player says so.
    pub(super) fn read(&mut self, media: Media, player: Option<Entity<WebView>>, file: Option<PathBuf>) {
        self.state = match (&media, &player) {
            (Media::Video { file: Some(_), .. }, None) => Media::Failed("The video could not be read.".into()),
            _ => media,
        };
        self.player = player;
        self.file = file;
    }

    /// The image as the lightbox and Download take it, once read.
    pub(super) fn attachment(&self) -> Option<crate::attachments::Attachment> {
        self.state.attachment()
    }

    /// Whether it read and can show: Full view applies.
    pub(super) fn ready(&self) -> bool {
        matches!(self.state, Media::Image { .. } | Media::Video { file: Some(_), .. })
    }

    /// Its place among the session's media (from 1, how many), and the paths before and after it.
    fn steps(&self) -> Option<(usize, usize, Option<String>, Option<String>)> {
        let (at, of) = media_position(&self.siblings, &self.path)?;
        Some((
            at,
            of,
            media_neighbor(&self.siblings, &self.path, false),
            media_neighbor(&self.siblings, &self.path, true),
        ))
    }

    /// ⋯ for media: Open with default app and Download…, each only when it applies, as in the Library's menu; Full
    /// view first when the header has no room for its button.
    pub(super) fn menu(&self, mut menu: PopupMenu, narrow: bool, workspace: WeakEntity<Workspace>) -> PopupMenu {
        let file = self.file.clone();
        if narrow && self.ready() {
            let full = workspace.clone();
            menu = menu
                .item(PopupMenuItem::new("Full view").on_click(move |_, window, cx| {
                    if let Some(workspace) = full.upgrade() {
                        workspace.update(cx, |this, cx| this.artifact_media_full_view(window, cx));
                    }
                }))
                .separator();
        }
        let bytes = self.attachment().map(|image| image.bytes.clone());
        if let Some(file) = file.clone() {
            menu = menu
                .item(PopupMenuItem::new("Open with default app").on_click(move |_, _, cx| cx.open_with_system(&file)));
        }
        if file.is_some() || bytes.is_some() {
            let name = code_media::file_name(&self.path);
            menu = menu.item(
                PopupMenuItem::new("Download…")
                    .on_click(move |_, _, cx| download(name.clone(), bytes.clone(), file.clone(), cx)),
            );
        }
        menu
    }

    /// ‹ 1 of 2 ›: its place among the session's media, when it has more than one. `narrow` keeps the arrows only.
    pub(super) fn render_stepper(
        &self,
        narrow: bool,
        palette: Palette,
        workspace: WeakEntity<Workspace>,
    ) -> Option<AnyElement> {
        let (at, of, back, forward) = self.steps().filter(|(_, of, _, _)| *of > 1)?;
        let arrow = |id: &'static str, icon: Lucide, to: Option<String>, forward: bool| {
            // The arrows say what they do. At an end, the tooltip says why the arrow is dim.
            let why = if forward {
                "This is the last screenshot or video"
            } else {
                "This is the first screenshot or video"
            };
            let workspace = workspace.clone();
            bar_button(id, icon, palette)
                .debug_selector(move || id.into())
                .aria_label(if forward { "Next" } else { "Previous" })
                .when(to.is_none(), |button| {
                    button.opacity(0.4).cursor_default().tip_disabled(why)
                })
                .on_click(move |_, window, cx| {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.step_artifact_media(forward, window, cx));
                    }
                })
        };
        Some(
            h_flex()
                .flex_none()
                .items_center()
                .child(arrow("media-back", Lucide::ChevronLeft, back, false))
                .when(!narrow, |stepper| {
                    stepper.child(
                        div()
                            .px(px(2.))
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .debug_selector(|| "media-position".into())
                            .child(format!("{at} of {of}")),
                    )
                })
                .child(arrow("media-forward", Lucide::ChevronRight, forward, true))
                .into_any_element(),
        )
    }

    /// The image fitted to the tab, the video's player, or what stops it from showing. A click in the tab moves the
    /// keys to `focus`, so ← → step.
    pub(super) fn render(&self, focus: FocusHandle, palette: Palette) -> AnyElement {
        let file = self.file.clone();
        let name = code_media::file_name(&self.path);
        let stage = div()
            .id("artifact-media")
            .debug_selector(|| "artifact-media".into())
            .flex_1()
            .min_h(px(0.))
            .m(px(16.))
            .rounded(px(10.))
            .border_1()
            .border_color(palette.border)
            .bg(palette.background)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .on_click(move |_, window, cx| window.focus(&focus, cx));
        let note = |title: String, detail: Option<String>| {
            v_flex()
                .items_center()
                .gap(px(6.))
                .px(px(24.))
                .text_size(px(13.))
                .text_color(palette.muted)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground)
                        .child(title),
                )
                .children(detail.map(|detail| div().child(detail)))
        };
        match (&self.state, &self.player) {
            (Media::Image { image, .. }, _) => stage
                .child(
                    img(ImageSource::Image(Arc::clone(image)))
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            (Media::Video { .. }, Some(player)) => stage.child(player.clone()).into_any_element(),
            (Media::Loading, _) | (Media::Video { file: Some(_), .. }, None) => {
                stage.child(note(format!("Loading {name}…"), None)).into_any_element()
            }
            (Media::TooLarge(size), _) => stage
                .child(
                    note(inline_media::too_large(self.kind(), *size), None).when_some(file, |note, file| {
                        note.child(
                            Button::new("artifact-media-open")
                                .label("Open with default app")
                                .on_click(move |_, _, cx| cx.open_with_system(&file)),
                        )
                    }),
                )
                .into_any_element(),
            (Media::Failed(error), _) => stage
                .child(note(format!("Couldn't open {name}"), Some(error.clone())))
                .into_any_element(),
            (Media::Video { file: None, .. }, _) => stage
                .child(note(
                    format!("Couldn't open {name}"),
                    Some("It is not on this computer.".into()),
                ))
                .into_any_element(),
        }
    }
}

/// Whether `path` is a video or an image, by its extension.
pub(super) fn kind_of(path: &str) -> MediaKind {
    if super::answer_links::is_video(path) {
        MediaKind::Video
    } else {
        MediaKind::Image
    }
}

/// The media paths among `artifacts`, in the switcher's order.
pub(super) fn media_paths(artifacts: &[SessionArtifact]) -> Vec<String> {
    artifacts
        .iter()
        .filter_map(|artifact| match artifact {
            SessionArtifact::Media { path } => Some(path.clone()),
            SessionArtifact::Page { .. } => None,
        })
        .collect()
}

/// Where `shown` sits among `paths`: (its place from 1, how many). None when it is not among them.
pub(super) fn media_position(paths: &[String], shown: &str) -> Option<(usize, usize)> {
    let at = paths.iter().position(|path| path == shown)?;
    Some((at + 1, paths.len()))
}

/// The path before or after `shown` among `paths`; None at either end, as the version stepper stops at the first and
/// newest versions.
pub(super) fn media_neighbor(paths: &[String], shown: &str, forward: bool) -> Option<String> {
    let at = paths.iter().position(|path| path == shown)?;
    let to = if forward {
        at.checked_add(1)?
    } else {
        at.checked_sub(1)?
    };
    paths.get(to).cloned()
}

/// Ask where to save `name`, in Downloads under its own name, then write the image's `bytes` or copy the file `from`
/// there off the UI thread.
pub(super) fn download(name: String, bytes: Option<Arc<Vec<u8>>>, from: Option<PathBuf>, cx: &mut App) {
    let picked = cx.prompt_for_new_path(&crate::attachments::downloads_dir(), Some(&name));
    cx.spawn(async move |cx| {
        let path = match picked.await {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(error)) => {
                log::warn!("download dialog: {error}");
                return;
            }
        };
        let written = cx
            .background_spawn(async move {
                match (bytes, from) {
                    (Some(bytes), _) => std::fs::write(&path, bytes.as_slice()),
                    (None, Some(from)) => std::fs::copy(from, &path).map(|_| ()),
                    (None, None) => Ok(()),
                }
                .map_err(|error| (path, error))
            })
            .await;
        if let Err((path, error)) = written {
            log::warn!("download {}: {error}", path.display());
        }
    })
    .detach();
}

#[cfg(test)]
#[path = "artifact_media_tests.rs"]
mod tests;
