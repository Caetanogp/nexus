//! The Files part of a cloud session's Cloud panel: the files its agents saved in the machine's outputs folder
//! (`~/outputs`), which Nexus keeps after the machine sleeps or is gone. Each row has the file's name and size, and
//! Download, which asks Gateway for a short-lived link and opens it in the system browser, which saves the file.
//!
//! The list comes from Gateway only (`nexus_cloud::desktop::files`), so it shows while the machine sleeps and reading
//! it never wakes the machine. It is read each time the panel opens, and again on Check again. When this Gateway keeps
//! no files, the part does not show.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_cloud::desktop::files::{SessionFile, SessionFiles, size_words};

use super::{CloudPanel, on_cloud};
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use crate::workspace::{Workspace, glyph, menu_item_hover};

/// What the panel shows when the session has no file yet.
pub const NO_FILES: &str = "Files your agent saves in ~/outputs show here. They stay after the machine sleeps.";
/// What the panel shows while the list is read.
const READING: &str = "Reading files…";

/// The session's files, as last asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilesRead {
    Reading,
    Read(SessionFiles),
    Failed(SharedString),
}

impl Workspace {
    /// Ask Gateway for the files of session `id`'s Cloud panel.
    pub(super) fn check_cloud_files(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(panel) = self.cloud_panel(id) else {
            return;
        };
        let Some(session) = panel.session.clone() else {
            return;
        };
        panel.files = Some(FilesRead::Reading);
        let id = id.to_string();
        on_cloud(
            cx,
            move |cloud| async move { cloud.files(&session).await },
            move |this, answer, _| {
                if let Some(panel) = this.cloud_panel(&id) {
                    panel.files = Some(match answer {
                        Ok(files) => FilesRead::Read(files),
                        Err(error) => FilesRead::Failed(error.into()),
                    });
                }
            },
        );
        cx.notify();
    }

    /// Download: a fresh link for `file`, opened in the system browser, which saves it.
    fn cloud_download(&mut self, id: &str, file: &str, cx: &mut Context<Self>) {
        let Some(panel) = self.cloud_panel(id) else {
            return;
        };
        let Some(session) = panel.session.clone() else {
            return;
        };
        panel.problem = None;
        panel.downloading = Some(file.to_string());
        let (id, file) = (id.to_string(), file.to_string());
        on_cloud(
            cx,
            move |cloud| async move { cloud.file_link(&session, &file).await },
            move |this, answer, cx| {
                if let Some(panel) = this.cloud_panel(&id) {
                    panel.downloading = None;
                }
                match answer {
                    Ok(url) => crate::external_link::open(&url, cx),
                    Err(error) => {
                        if let Some(panel) = this.cloud_panel(&id) {
                            panel.problem = Some(error.into());
                        }
                    }
                }
            },
        );
        cx.notify();
    }

    /// The Files part, or None when this Gateway keeps no files (or the session has no Gateway id).
    pub(super) fn render_cloud_files(
        &self,
        panel: &CloudPanel,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let files = panel.files.as_ref()?;
        if matches!(files, FilesRead::Read(read) if !read.enabled) {
            return None;
        }
        let note = |text: SharedString| div().text_size(px(12.)).text_color(palette.muted).child(text);
        let reading = matches!(files, FilesRead::Reading);
        let again = panel.id.clone();
        let header = h_flex()
            .justify_between()
            .child(
                div()
                    .text_color(palette.foreground)
                    .font_weight(FontWeight::MEDIUM)
                    .child("Files"),
            )
            .child(
                div()
                    .id("cloud-files-again")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .when(reading, |button| button.opacity(0.45))
                    .when(!reading, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| menu_item_hover(style, palette))
                            .on_click(cx.listener(move |this, _, _, cx| this.check_cloud_files(&again, cx)))
                    })
                    .tip_icon("Check again")
                    .child(glyph(Lucide::RefreshCw, palette.icon).size(px(14.))),
            );
        let body = match files {
            FilesRead::Reading => note(READING.into()).into_any_element(),
            FilesRead::Failed(error) => note(error.clone()).into_any_element(),
            FilesRead::Read(read) if read.files.is_empty() => note(NO_FILES.into()).into_any_element(),
            FilesRead::Read(read) => v_flex()
                .id("cloud-files")
                .mx(px(-4.))
                .max_h(px(240.))
                .overflow_y_scroll()
                .children(
                    read.files
                        .iter()
                        .enumerate()
                        .map(|(at, file)| self.render_cloud_file(panel, at, file, palette, cx)),
                )
                .into_any_element(),
        };
        Some(
            v_flex()
                .gap(px(8.))
                .pt(px(4.))
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    /// One file: its icon, name (in full on hover when cut) and size, and Download.
    fn render_cloud_file(
        &self,
        panel: &CloudPanel,
        at: usize,
        file: &SessionFile,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = panel.downloading.as_deref() == Some(file.id.as_str());
        let (id, file_id) = (panel.id.clone(), file.id.clone());
        h_flex()
            .id(("cloud-file", at))
            .h(px(32.))
            .pl(px(8.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(8.))
            .hover(|style| menu_item_hover(style, palette))
            .child(glyph(Lucide::FileText, palette.icon).size(px(14.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(palette.foreground)
                    .child(crate::ui::tooltip::truncated(
                        ("cloud-file-name", at),
                        file.name().to_string(),
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(size_words(file.size)),
            )
            .child(
                div()
                    .id(("cloud-file-download", at))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .when(busy, |button| button.opacity(0.45))
                    .when(!busy, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.selected))
                            .on_click(cx.listener(move |this, _, _, cx| this.cloud_download(&id, &file_id, cx)))
                    })
                    .tip_icon("Download")
                    .child(glyph(Lucide::Download, palette.icon).size(px(14.))),
            )
            .into_any_element()
    }
}
