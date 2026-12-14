//! Moving between artifacts in the Artifacts tab, as Claude Desktop's side panel moves between panes: the header's
//! title opens a list of every artifact this session made (its pages, newest first, then the images and videos it
//! saved under `.nexus/artifacts/`), a stepper beside it moves between the open page's versions, and ⋯ holds the page's
//! actions (`page_header.rs`). Before, the title opened the actions, and another page could only be reached from its
//! card in the transcript.

use std::collections::HashMap;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{View, Workspace};
use crate::code::Block;
use crate::palette::Palette;

/// Something the session made that the Artifacts tab can show.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum SessionArtifact {
    /// A page, at the newest version the session wrote; a Code session's cards name none (they open the latest).
    Page {
        id: String,
        title: String,
        format: Option<String>,
        version: Option<u32>,
    },
    /// An image or a video an answer saved, by the path the answer wrote.
    Media { path: String },
}

impl SessionArtifact {
    /// What names it among the session's artifacts: a page's id, or a file's path.
    pub(super) fn key(&self) -> &str {
        match self {
            Self::Page { id, .. } => id,
            Self::Media { path } => path,
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Page { title, .. } => title.clone(),
            Self::Media { path } => path.rsplit('/').next().unwrap_or(path).to_string(),
        }
    }

    /// The quiet note at the row's end: a page's kind and version, or a file's kind.
    pub(super) fn note(&self) -> String {
        match self {
            Self::Page { format, version, .. } => {
                let kind = crate::library::Kind::of_format(format.as_deref()).name();
                match version {
                    Some(version) => format!("{kind} · v{version}"),
                    None => kind.to_string(),
                }
            }
            Self::Media { path } if super::answer_links::is_video(path) => "Video".into(),
            Self::Media { .. } => "Image".into(),
        }
    }

    pub(super) fn icon(&self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName as Lucide;
        match self {
            Self::Page { format, .. } if format.as_deref() == Some("md") => Lucide::FileText,
            Self::Page { .. } => Lucide::AppWindow,
            Self::Media { path } if super::answer_links::is_video(path) => Lucide::Video,
            Self::Media { .. } => Lucide::Image,
        }
    }
}

/// A Code session's artifacts, from its blocks: pages newest first (by their last write), then media newest first.
pub(super) fn code_artifacts(blocks: &[Block]) -> Vec<SessionArtifact> {
    let mut pages: Vec<SessionArtifact> = Vec::new();
    let mut media: Vec<SessionArtifact> = Vec::new();
    for block in blocks.iter().rev() {
        match block {
            Block::Page { page_id, title, .. } => {
                let known = pages
                    .iter_mut()
                    .find(|page| matches!(page, SessionArtifact::Page { id, .. } if id == page_id));
                match known {
                    // A later card without a title keeps the title an earlier one named.
                    Some(SessionArtifact::Page { title: known, .. }) if known.is_empty() => {
                        *known = title.clone().unwrap_or_default();
                    }
                    Some(_) => {}
                    None => pages.push(SessionArtifact::Page {
                        id: page_id.clone(),
                        title: title.clone().unwrap_or_default(),
                        format: None,
                        version: None,
                    }),
                }
            }
            Block::Text(text) => {
                for path in super::answer_links::media_in(text).into_iter().rev() {
                    if !media
                        .iter()
                        .any(|seen| matches!(seen, SessionArtifact::Media { path: known } if *known == path))
                    {
                        media.push(SessionArtifact::Media { path });
                    }
                }
            }
            _ => {}
        }
    }
    for page in &mut pages {
        if let SessionArtifact::Page { title, .. } = page
            && title.is_empty()
        {
            *title = "Nexus page".into();
        }
    }
    pages.extend(media);
    pages
}

/// A chat's artifacts, from its answers' pages in order: each page once, newest first, at its newest version.
pub(super) fn chat_artifacts<'a>(
    pages: impl DoubleEndedIterator<Item = &'a crate::model::PageBlock>,
) -> Vec<SessionArtifact> {
    let mut found: Vec<SessionArtifact> = Vec::new();
    for block in pages.rev() {
        let known = found
            .iter_mut()
            .find(|page| matches!(page, SessionArtifact::Page { id, .. } if *id == block.page_id));
        match known {
            Some(SessionArtifact::Page {
                version: Some(version), ..
            }) => *version = (*version).max(block.version),
            Some(_) => {}
            None => found.push(SessionArtifact::Page {
                id: block.page_id.clone(),
                title: block.title.clone(),
                format: Some(block.format.clone()).filter(|format| !format.is_empty()),
                version: Some(block.version),
            }),
        }
    }
    found
}

/// The newest version the app has seen of each page, by id, so the stepper knows how far forward it goes. A page
/// opened at its latest names it; stepping back keeps it. Another sign-in clears it with the kept pages.
#[derive(Default)]
pub(super) struct PageVersions(HashMap<String, u32>);

impl PageVersions {
    pub(super) fn saw(&mut self, page: &str, version: u32) {
        let newest = self.0.entry(page.to_string()).or_insert(version);
        *newest = (*newest).max(version);
    }

    pub(super) fn newest(&self, page: &str) -> Option<u32> {
        self.0.get(page).copied()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// Where the stepper can go from `shown` when the newest version is `newest`: (back, forward).
pub(super) fn steps(shown: u32, newest: u32) -> (Option<u32>, Option<u32>) {
    let back = (shown > 1).then(|| shown - 1);
    let forward = (shown < newest).then(|| shown + 1);
    (back, forward)
}

impl Workspace {
    /// The open session's artifacts, for the header's switcher. Empty outside a chat or a Code session.
    pub(super) fn session_artifacts(&self, cx: &App) -> Vec<SessionArtifact> {
        match &self.view {
            View::Code(view) => {
                let mut found = code_artifacts(&view.blocks);
                // A Code session's files are not on this computer when a server runs it: its media cannot open here.
                if !self.code_media_openable() {
                    found.retain(|artifact| matches!(artifact, SessionArtifact::Page { .. }));
                }
                found
            }
            View::Chat => chat_artifacts(
                self.open_chat
                    .entries(cx)
                    .iter()
                    .filter_map(|entry| entry.page.as_ref()),
            ),
            _ => Vec::new(),
        }
    }

    /// Whether the Artifacts tab can open here with nothing made yet: in a started session or a chat, signed in. The
    /// Workbench's overview, its "+" and the tab's key then offer it, on the Library page (`artifact_list.rs`).
    pub(super) fn offers_artifacts_page(&self) -> bool {
        let scope = match &self.view {
            View::Code(view) => !view.is_draft(),
            View::Chat => true,
            _ => false,
        };
        scope && !self.is_local() && !self.library_reading() && self.account_gateway().is_some()
    }

    /// Note that the person opened the Artifacts tab here: with nothing of the session's to show, it stays on the
    /// Library page.
    pub(super) fn mark_artifacts_page(&mut self, cx: &App) {
        self.side.artifacts_page = self.offers_artifacts_page().then(|| self.artifact_scope_key(cx));
    }

    /// Whether the Artifacts tab shows the Library page though the session made nothing: the person opened it here.
    pub(super) fn shows_artifacts_page(&self, cx: &App) -> bool {
        self.page.is_none()
            && !self.side.lists_artifacts()
            && self
                .side
                .artifacts_page
                .as_ref()
                .is_some_and(|key| *key == self.artifact_scope_key(cx))
            && self.offers_artifacts_page()
    }

    /// Whether `artifact` is what the Artifacts tab shows.
    pub(super) fn shows_artifact(&self, artifact: &SessionArtifact) -> bool {
        match artifact {
            SessionArtifact::Page { id, .. } => self.page_id().is_some_and(|shown| shown == id),
            SessionArtifact::Media { path } => self.artifact_media().is_some_and(|shown| shown.path() == path),
        }
    }

    /// The switcher's rows: every artifact of the session, the shown one checked.
    pub(super) fn artifact_switcher_menu(
        &self,
        mut menu: PopupMenu,
        artifacts: Vec<SessionArtifact>,
        palette: Palette,
        cx: &Context<Self>,
    ) -> PopupMenu {
        menu = menu.label(format!("This session · {}", artifacts.len()));
        let mut media_started = false;
        for artifact in artifacts {
            if matches!(artifact, SessionArtifact::Media { .. }) && !media_started {
                media_started = true;
                menu = menu.separator();
            }
            let label = artifact.label();
            let note = artifact.note();
            let checked = self.shows_artifact(&artifact);
            let icon = artifact.icon();
            let workspace = cx.entity().downgrade();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    h_flex()
                        .w_full()
                        .min_w(px(220.))
                        .gap(px(12.))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(label.clone()))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(palette.faint)
                                .child(note.clone()),
                        )
                })
                .icon(Icon::new(icon))
                .checked(checked)
                .on_click(move |_, window, cx| {
                    // The window may have closed while the menu was open.
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |this, cx| this.open_session_artifact(&artifact, window, cx));
                    }
                }),
            );
        }
        menu
    }

    /// Open a switcher row in the Artifacts tab: a page (again at once when it is the one shown), or an image or a
    /// video (`artifact_media.rs`).
    pub(super) fn open_session_artifact(
        &mut self,
        artifact: &SessionArtifact,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shows_artifact(artifact) {
            return;
        }
        match artifact {
            SessionArtifact::Page { id, version, .. } => match (version, &self.view) {
                (Some(version), View::Chat) => self.open_page_version(id, *version, cx),
                _ => self.open_code_page(id, false, cx),
            },
            SessionArtifact::Media { path } => self.open_answer_media(path, window, cx),
        }
    }

    /// The open page's shown version and the newest the app knows, for the stepper. None for a page Gateway did not
    /// name a version of.
    pub(super) fn page_version_steps(&self) -> Option<(u32, u32)> {
        let id = self.page_id()?;
        let shown = self.page_shown_version()?;
        let newest = self.page_open.versions.newest(id).unwrap_or(shown).max(shown);
        Some((shown, newest))
    }

    /// Show version `version` of page `id` in the Artifacts tab: at once when it is still loaded, else Gateway signs
    /// its address. Its card, if it has one at that version, reads "Opened".
    pub(super) fn open_page_version(&mut self, id: &str, version: u32, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        self.page_open.block = Some((id.to_string(), version));
        if self.show_kept_page(&format!("{id}@{version}"), cx) {
            return;
        }
        crate::web::warm();
        self.page_open.auto = false;
        let path = self.artifact_requested(self.page_path(id, cx));
        account_gateway.frame_page_version(id.to_string(), version, path);
        cx.notify();
    }

    /// The stepper's ‹ or ›: the open page's version before or after the shown one.
    pub(super) fn step_page_version(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(id) = self.page_id().map(str::to_string) else {
            return;
        };
        let Some((shown, newest)) = self.page_version_steps() else {
            return;
        };
        let (back, ahead) = steps(shown, newest);
        if let Some(version) = if forward { ahead } else { back } {
            self.open_page_version(&id, version, cx);
        }
    }

    /// Nexus UI's address for page `id`, which a signed page address is minted for.
    pub(super) fn page_path(&self, id: &str, cx: &App) -> String {
        match self.org_scope.account(cx).map(|account| account.org.clone()) {
            Some(org) => format!("/app/{org}/pages/{id}"),
            None => format!("/app?next=/pages/{id}"),
        }
    }
}

#[cfg(test)]
#[path = "artifact_switcher_tests.rs"]
mod tests;
