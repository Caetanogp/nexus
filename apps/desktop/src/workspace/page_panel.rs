//! The open page, as the Nexus app's (`ui/src/components/nexus-ui/pages/page-panel.tsx`): an artifact or a Nexus
//! Page under a header (`page_header.rs`) with its artifact switcher, versions, Share, actions and full view. It shows in the Workbench's Artifacts
//! tab (`side_pane.rs`) on every screen, Chat included. A page is a [`WebView`], so it draws inside this
//! window like any other element; a shared chat is its Markdown, drawn natively.
//!
//! Full view is the Workbench maximized on Artifacts. The header's button and [`TogglePageFullView`] turn
//! it on and off, Esc leaves it, and so do a design canvas's own Full view button and Escape (`page_canvas.rs`). A
//! design or a deck the person opened starts in full view, once per page in a run of the app.
//!
//! A board's ⋯, as in Nexus UI: the canvas's Regenerate, Make 3 variants or Keep this variant shows
//! a bar under the header with the question, its action and Cancel. The page's own scripts can post the same message,
//! so nothing runs before that click. Then Gateway opens a chat of the person's on the page
//! (`POST /v1/pages/{id}/boards/ask`), and the app goes there and sends its instruction, whose turn writes the next
//! version.

use std::time::{Duration, Instant};

use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::sharing::Audience;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::artifact_media::{self, ArtifactMedia};
use super::artifact_slots::{Landing, Switch};
use super::glass::FloatingGround;
use super::page_canvas::{self, Ask, Kind, Message};
use super::page_comment_anchors::Anchor;
use super::page_comment_card::{self as comment_card, CardAt, CardEvent, CardOn, PageCommentCard};
use super::page_comments::{self as comments_rail, PageCommentsRail, RailEvent};
use super::page_loading::{self, PageLoading};
use super::page_share::{PageShare, PageShareEvent, SharedPage, Sharer, Tab};
use super::side_pane::Tool;
use super::{Place, Workspace, transcript};
use crate::gateway::{ChatText, PageFrame, Verb};
use crate::library::Row;
use crate::model::SessionSummary;
use crate::pages::{fetch, ui};
use crate::palette::Palette;
use crate::web::{WebEvent, WebView};

actions!(workspace, [TogglePageFullView]);
// Alt+C: the open page's comment mode (`page_header.rs`).
actions!(workspace, [TogglePageCommentMode]);

pub(super) struct PagePanel {
    title: SharedString,
    /// Nexus UI's address for it, for Open in browser; none for a page opened by address.
    link: Option<String>,
    content: Content,
    /// The chat answer's page and version it shows, so that answer's card reads "Opened".
    pub(super) block: Option<(String, u32)>,
    /// Gateway's `page@version` for what it shows, when it named one: the key a kept page shows again by.
    version_key: Option<String>,
    /// The page's id, when Gateway named it: what a board ask goes to.
    page_id: Option<String>,
    /// Where the reader is on its canvas (`page_canvas::Message::View`): the next version of the page opens there, as
    /// Nexus UI's frame does.
    view: Option<String>,
    /// The Library row the person opened it from, if they did.
    opened_row: Option<String>,
    /// Its item in the Library, for the header's title menu and Share: found again whenever the lists arrive.
    item: Option<Row>,
    /// Whether someone else can open the item (`Lists::shared`), for Share's label: found with it.
    shared: bool,
    /// A board ask from the canvas, waiting for the person's click in the bar.
    board_pending: Option<(Ask, String)>,
    /// What runs while Gateway opens the chat, or why it could not.
    board_busy: Option<String>,
    board_error: Option<String>,
    /// Gateway named the page: its title holds, and the document's own `<title>` does not replace it.
    named: bool,
    /// What shows while the page opens, until it faded out over the page; and whether the page shows.
    loading: Option<Entity<PageLoading>>,
    page_shown: bool,
    /// Where a page loads from, for loading it again; none for a shared chat.
    source: Option<PageSource>,
    /// The page failed once and loaded again on its own: the next failure says so instead.
    retried: bool,
    /// The page's comments (`page_comments.rs`), for a page Gateway named; and whether the rail shows.
    comments: Option<(Entity<PageCommentsRail>, Subscription)>,
    comments_shown: bool,
    /// A doc's selected passage and the point under its end, for the Comment button over the page.
    selection: Option<(Anchor, (f32, f32))>,
    /// The comment card open over the page (`page_comment_card.rs`).
    card: Option<(Entity<PageCommentCard>, Subscription)>,
    /// Comment mode: the page takes no clicks, and a click or a drag comments (`page_doc_comments.js`). Per page, as
    /// the person last left it there.
    comment_mode: bool,
    /// When the person last saw the comments (`paths::comments_seen`), for the header's unread dot.
    comments_seen: Option<String>,
    /// The thread whose pin the pointer is over, and the pin's top right: its preview shows there.
    pin_preview: Option<(String, (f32, f32))>,
    /// The Share popover (`page_share.rs`) once opened, kept while the page shows so Share's icon keeps the general
    /// access it read; and whether it shows.
    share: Option<(Entity<PageShare>, Subscription)>,
    share_shown: bool,
    _title: Option<Subscription>,
}

/// The open page's comments as the header's button shows them (`page_header.rs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CommentsState {
    /// The open threads, once read.
    pub(super) open: Option<usize>,
    /// Whether the list shows.
    pub(super) shown: bool,
    /// Whether comment mode is on.
    pub(super) mode: bool,
    /// Whether someone else wrote since the person last saw the comments.
    pub(super) unread: bool,
}

/// The comments list's width in a pane `pane_width` wide: the card's, or the pane less its insets when narrower.
pub(super) fn list_width(pane_width: f32) -> f32 {
    let inset = super::page_comments::POPOVER_INSET;
    super::page_comments::POPOVER_WIDTH.min(pane_width - 2. * inset).max(0.)
}

/// What a try of a page loads, and what its failure report names.
#[derive(Clone)]
struct PageSource {
    /// Its signed address, which expires ([`expired`]).
    url: String,
    /// Gateway's path for a fresh address ([`PageFrame::mint`]).
    mint: Option<String>,
    host: Option<String>,
    report_id: Option<String>,
    version_key: Option<String>,
    /// The page by its Nexus UI address, and whether the app opened it on its own: the open-in-full-view-once rule.
    key: String,
    auto: bool,
    /// The version of the same page shown before it (`page@version`): its last picture shows while this one opens.
    previous_key: Option<String>,
}

/// How long a page may take to load before it counts as failed, unless it drew.
const LOAD_TIMEOUT: Duration = Duration::from_secs(15);

/// What a failed try of a page leads to.
#[derive(Debug, PartialEq)]
enum AfterFailure {
    /// A notice of ours (403, 404, 502) explains itself, and would only show again: it stays.
    Keep,
    /// The first failure the engine reports (no answer, a reset, a timeout): the page loads again, on its own.
    Retry,
    /// The second: the failure card ([`page_loading::failed`]) replaces the engine's error page.
    Explain,
}

/// What follows a failed try: `status` is the host's answer, if it sent one.
fn after_failure(status: Option<u16>, retried: bool) -> AfterFailure {
    match status {
        Some(_) => AfterFailure::Keep,
        None if retried => AfterFailure::Explain,
        None => AfterFailure::Retry,
    }
}

/// Whether the signed page address `url` is no use any more at `now` (Unix seconds): its `exp` (`pages-host`), less
/// the time a load takes, has passed. An address without one never expires.
fn expired(url: &str, now: u64) -> bool {
    const MARGIN: u64 = 30;
    url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(name, _)| name == "exp")
                .and_then(|(_, exp)| exp.parse::<u64>().ok())
        })
        .is_some_and(|exp| exp <= now + MARGIN)
}

/// The host a page is served from, for its failure report and card: only a plain host name.
fn page_host(url: &str) -> Option<String> {
    url::Url::parse(url).ok().and_then(|url| {
        let host = url.host_str()?.to_ascii_lowercase();
        (host.len() <= 253
            && host
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-".contains(&byte)))
        .then_some(host)
    })
}

/// The version Gateway's `page@version` key names, for a new comment's version.
fn shown_version(key: Option<&str>) -> Option<u32> {
    key?.rsplit_once('@')?.1.parse().ok()
}

/// What another version of the open page keeps of its comments: the same list (its threads, and Nexus's conversations
/// still running), the card open on it, and whether the list shows. Nothing reloads, and nothing the reader typed goes.
#[derive(Default)]
struct KeptComments {
    list: Option<(Entity<PageCommentsRail>, Subscription)>,
    card: Option<(Entity<PageCommentCard>, Subscription)>,
    shown: bool,
}

impl KeptComments {
    fn take(panel: &mut PagePanel) -> Self {
        KeptComments {
            list: panel.comments.take(),
            card: panel.card.take(),
            shown: panel.comments_shown,
        }
    }
}

/// Whether the document's own `<title>` becomes the header's: only when Gateway named none, and never the blank
/// document the page opens on while its startup script goes in place.
fn takes_document_title(named: bool, title: &str) -> bool {
    !named && title != "about:blank" && !title.trim().is_empty()
}

enum Content {
    Web(Entity<WebView>),
    Text(Entity<TextViewState>, ScrollHandle),
    /// A page loading again waits for Gateway to sign a fresh address: only the outline shows.
    Pending,
    /// A page that did not load, twice: the failure card.
    Failed,
    /// A screenshot or a video the session saved (`artifact_media.rs`).
    Media(super::artifact_media::ArtifactMedia),
}

impl PagePanel {
    /// The Artifacts tab showing `media`, an image or a video: no page, so no versions, Share, comments or Reload.
    pub(super) fn showing_media(media: super::artifact_media::ArtifactMedia) -> Self {
        PagePanel {
            title: crate::code_media::file_name(media.path()).into(),
            link: None,
            content: Content::Media(media),
            block: None,
            version_key: None,
            page_id: None,
            view: None,
            opened_row: None,
            item: None,
            shared: false,
            board_pending: None,
            board_busy: None,
            board_error: None,
            named: true,
            loading: None,
            page_shown: true,
            source: None,
            retried: false,
            comments: None,
            comments_shown: false,
            selection: None,
            card: None,
            comment_mode: false,
            comments_seen: None,
            pin_preview: None,
            share: None,
            share_shown: false,
            _title: None,
        }
    }

    pub(super) fn media(&self) -> Option<&super::artifact_media::ArtifactMedia> {
        match &self.content {
            Content::Media(media) => Some(media),
            _ => None,
        }
    }

    pub(super) fn media_mut(&mut self) -> Option<&mut super::artifact_media::ArtifactMedia> {
        match &mut self.content {
            Content::Media(media) => Some(media),
            _ => None,
        }
    }

    /// Whether this panel shows `view`.
    fn shows(&self, view: &Entity<WebView>) -> bool {
        self.shows_id(view.entity_id())
    }

    fn shows_id(&self, view: EntityId) -> bool {
        matches!(&self.content, Content::Web(shown) if shown.entity_id() == view)
    }

    /// The failure card replaces the page, and its web view closes.
    fn fail(&mut self) {
        self.content = Content::Failed;
        self.loading = None;
        self.page_shown = false;
        self._title = None;
    }
}

/// How many pages the Artifacts tab keeps loaded besides the one it shows, and for how long. Going back to it shows it
/// at once: no Gateway round trip, no load, no picture. One covers going back and forth between two artifacts or two
/// versions. Each kept page is a page in the web engine with its memory (about 200 MiB of resident memory for a page
/// of images, measured), and the engine does not exit for idle while one is kept: so one, for as long as the engine
/// waits for idle (`web/client.rs`).
const KEPT_PAGES: usize = 1;
const KEEP_PAGE_FOR: Duration = Duration::from_secs(180);

/// A page the Artifacts tab showed, by Gateway's `page@version`. A version never changes, so it shows again as it was.
/// Another sign-in or organization drops them all ([`Workspace::drop_kept_pages`]).
pub(super) struct KeptPage {
    key: String,
    panel: PagePanel,
    at: Instant,
}

/// A scope's artifact while another scope shows (`artifact_slots.rs`).
pub(super) struct Parked {
    artifact: ParkedArtifact,
    /// The Code page seen (`CodeState::code_page_seen`) as the scope left it: its cards read "Opened" against it.
    seen: Option<(String, i64)>,
}

/// How a parked artifact shows again. Only what is cheap to hold stays loaded: a page is a page in the web engine, so
/// it goes to the kept pages ([`KEPT_PAGES`]) and opens again from there, or from Gateway once they let it go.
enum ParkedArtifact {
    /// A shared chat's text.
    Live(Box<PagePanel>),
    /// A version of a page, and the card that opened it.
    Version {
        id: String,
        version: u32,
        block: Option<(String, u32)>,
    },
    /// An image or a video a session's answer saved, by its path.
    Media(String),
    /// A page whose address arrived after the person left its scope.
    Frame {
        frame: PageFrame,
        block: Option<(String, u32)>,
    },
    /// A shared chat whose text arrived after the person left its scope.
    Text(ChatText),
}

/// The loading outline, under the page while it opens and over it once it shows (to fade out over it).
fn loading_layers<T: Clone>(loading: Option<&T>, shown: bool) -> (Option<T>, Option<T>) {
    match loading {
        Some(loading) if shown => (None, Some(loading.clone())),
        Some(loading) => (Some(loading.clone()), None),
        None => (None, None),
    }
}

/// Record completed loads before filtering events from an inactive page.
fn track_page_event(event: &WebEvent, address: Option<&str>, shown: bool, loaded: &AtomicBool) -> bool {
    if let WebEvent::Loading(state) = event
        && !state.loading
        && address.is_some_and(|address| address != "about:blank")
    {
        loaded.store(true, Ordering::Relaxed);
    }
    shown
}

impl Workspace {
    /// Show `path`, an image or a video the open Code session's answer saved, in the Artifacts tab
    /// (`artifact_media.rs`). The transcript's card may have read it already; else it is read off the UI thread.
    pub(super) fn open_answer_media(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let super::View::Code(view) = &self.view else {
            return;
        };
        // A server's or cloud machine's images are read from it, as the transcript's cards read them; its videos are
        // copied here for the player. None for a host that does not show media.
        let Some(source) = self.media_source(&view.id) else {
            return;
        };
        // A machine's video card has no file here yet: it is copied now.
        let read = view
            .media
            .get(path)
            .filter(|media| {
                !matches!(
                    media,
                    crate::code_media::Media::Loading | crate::code_media::Media::Video { file: None, .. }
                )
            })
            .cloned();
        let siblings = artifact_media::media_paths(&self.session_artifacts(cx));
        self.keep_shown_page(cx);
        self.page = Some(PagePanel::showing_media(ArtifactMedia::new(path, siblings)));
        self.side.page_replaced();
        let path = path.to_string();
        match read {
            Some(media) => self.artifact_media_read(&path, media, window, cx),
            None => {
                let load = cx.background_executor().spawn(crate::code_media::load_to_open(
                    source,
                    path.clone(),
                    artifact_media::kind_of(&path),
                ));
                cx.spawn_in(window, async move |this, cx| {
                    let media = load.await;
                    this.update_in(cx, |this, window, cx| {
                        this.artifact_media_read(&path, media, window, cx)
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// `path` was read: show it, if the Artifacts tab still shows it. A video gets its player.
    fn artifact_media_read(
        &mut self,
        path: &str,
        media: crate::code_media::Media,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.artifact_media().is_none_or(|shown| shown.path() != path) {
            return;
        }
        let player = match &media {
            crate::code_media::Media::Video { file: Some(file), .. } => match url::Url::from_file_path(file) {
                Ok(url) => Some(cx.new(|cx| WebView::document(url.as_str(), window, cx))),
                Err(()) => {
                    log::warn!("artifact video {}: not a file address", file.display());
                    None
                }
            },
            _ => None,
        };
        let file = self.answer_file(path, &media);
        if let Some(shown) = self.page.as_mut().and_then(PagePanel::media_mut) {
            shown.read(media, player, file);
        }
        cx.notify();
    }

    /// Where `path`, read as `media`, is on this computer: a video's own file, else the session folder's, when it is
    /// there. Looked up once as it is read, not as the tab draws.
    fn answer_file(&self, path: &str, media: &crate::code_media::Media) -> Option<std::path::PathBuf> {
        if let crate::code_media::Media::Video { file: Some(file), .. } = media {
            return Some(file.clone());
        }
        let super::View::Code(view) = &self.view else {
            return None;
        };
        let folder = self.code.as_ref()?.folder(&view.id).ok()?;
        let full = folder.path.join(path);
        full.is_file().then_some(full)
    }

    /// ‹ in an open artifact's header: back to the Library page in the Artifacts tab (`artifact_list.rs`), its row
    /// marked. A page stays loaded for a while, so opening it again is quick (`keep_shown_page`).
    pub(super) fn show_artifact_list(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.page.as_ref().and_then(|panel| panel.opened_row.clone()) {
            self.library.last_read = Some(row);
        }
        self.keep_shown_page(cx);
        self.page = None;
        // The tab stays, on the page, though the session made nothing.
        self.mark_artifacts_page(cx);
        self.side.page_returned(false);
        cx.notify();
    }

    /// Where `path`, one of the session's images or videos, is on this computer, for its line's ⋯ on the Artifacts
    /// tab's Library page (`artifact_list.rs`). Looked up as the menu opens, not as the page draws.
    pub(super) fn media_file(&self, path: &str) -> Option<std::path::PathBuf> {
        let super::View::Code(view) = &self.view else {
            return None;
        };
        let media = view
            .media
            .get(path)
            .cloned()
            .unwrap_or(crate::code_media::Media::Loading);
        self.answer_file(path, &media)
    }

    /// The image or video the Artifacts tab shows, if it shows one.
    pub(super) fn artifact_media(&self) -> Option<&ArtifactMedia> {
        self.page.as_ref()?.media()
    }

    /// ‹ or ›, and ← →: the session's media item before or after the shown one. The list is read again, so media an
    /// answer saved since shows too.
    pub(super) fn step_artifact_media(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.artifact_media().map(|shown| shown.path().to_string()) else {
            return;
        };
        let paths = artifact_media::media_paths(&self.session_artifacts(cx));
        if let Some(path) = artifact_media::media_neighbor(&paths, &shown, forward) {
            self.open_answer_media(&path, window, cx);
        }
    }

    /// ← and → step through media while it shows and the Workbench has the keys (in Full view, or after a click in
    /// the tab): not while typing in the composer. False when they are not the tab's.
    pub(super) fn artifact_media_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.artifact_media().is_none() || !self.side.showing(Tool::Artifacts) || !self.focus.is_focused(window) {
            return false;
        }
        match key {
            "left" => self.step_artifact_media(false, window, cx),
            "right" => self.step_artifact_media(true, window, cx),
            _ => return false,
        }
        true
    }

    /// Full view on media: an image opens in the lightbox, a video maximizes the tab as a page does.
    pub(super) fn artifact_media_full_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.artifact_media() else {
            return;
        };
        match shown.kind() {
            nexus_workbench::inline_media::MediaKind::Image => {
                if let Some(image) = shown.attachment() {
                    self.open_image(&[image], 0, cx);
                }
            }
            nexus_workbench::inline_media::MediaKind::Video => self.toggle_page_full_view(window, cx),
        }
    }

    /// Whether Full view applies to the shown media: it read.
    pub(super) fn artifact_media_ready(&self) -> bool {
        self.artifact_media().is_some_and(ArtifactMedia::ready)
    }

    /// The screen shows `scope` now (`artifact_slots.rs`'s key): the shown artifact parks under the scope it was
    /// for, and `scope`'s own comes back, so every session keeps its own Artifacts tab.
    pub(super) fn switch_artifacts(&mut self, scope: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (from, back) = match self.side.artifacts.switch(scope) {
            Switch::Same | Switch::Keep => return,
            Switch::Swap { from, back } => (from, back),
        };
        let seen = self.code_state.code_page_seen.take();
        if let Some(from) = from
            && let Some(artifact) = self.park_shown(cx)
        {
            self.side.artifacts.park(from, Parked { artifact, seen });
        }
        // `park_shown` took the page: a scope that had none shows none.
        self.page = None;
        if let Some(parked) = back {
            self.restore_parked(parked, window, cx);
        }
        // What comes back is not new: the Workbench does not open on it.
        self.side.page_returned(self.page.is_some());
        cx.notify();
    }

    /// Take the shown artifact off screen as it parks.
    fn park_shown(&mut self, cx: &mut Context<Self>) -> Option<ParkedArtifact> {
        let panel = self.page.take()?;
        if let Content::Media(media) = &panel.content {
            return Some(ParkedArtifact::Media(media.path().to_string()));
        }
        if matches!(panel.content, Content::Text(..)) {
            return Some(ParkedArtifact::Live(Box::new(panel)));
        }
        let (id, version) = panel.version_key.as_deref()?.rsplit_once('@')?;
        let (id, version) = (id.to_string(), version.parse().ok()?);
        let block = panel.block.clone();
        // Loaded, it stays so a while: going back shows it at once.
        self.page = Some(panel);
        self.keep_shown_page(cx);
        Some(ParkedArtifact::Version { id, version, block })
    }

    /// Show again what a scope showed when the person left it.
    fn restore_parked(&mut self, parked: Parked, window: &mut Window, cx: &mut Context<Self>) {
        self.code_state.code_page_seen = parked.seen;
        match parked.artifact {
            ParkedArtifact::Live(panel) => {
                self.page = Some(*panel);
                self.find_page_item(cx);
            }
            ParkedArtifact::Version { id, version, block } => {
                self.page_open.block = block;
                self.page_open.auto = false;
                if self.show_kept_page(&format!("{id}@{version}"), cx) {
                    return;
                }
                let Some(account_gateway) = self.account_gateway() else {
                    self.page_open.block = None;
                    return;
                };
                let path = self.page_path(&id, cx);
                self.side
                    .artifacts
                    .request(path.clone(), true, self.page_open.block.clone());
                account_gateway.frame_page_version(id, version, path);
            }
            ParkedArtifact::Media(path) => self.open_answer_media(&path, window, cx),
            ParkedArtifact::Frame { frame, block } => {
                self.page_open.block = block;
                self.page_open.auto = false;
                self.open_page(frame, window, cx);
            }
            ParkedArtifact::Text(chat) => self.open_chat_text(chat, cx),
        }
    }

    /// A page's address arrived: it shows, or parks for the scope that asked for it when the person left it.
    pub(super) fn page_framed(&mut self, frame: PageFrame, window: &mut Window, cx: &mut Context<Self>) {
        match self.side.artifacts.land(&frame.path) {
            Landing::Unasked => self.open_page(frame, window, cx),
            Landing::Here { restore, block } => {
                self.page_open.block = block;
                self.open_page(frame, window, cx);
                if restore {
                    self.side.page_returned(self.page.is_some());
                }
            }
            Landing::Elsewhere { scope, block } => {
                // The answer is for a scope the person left: what is opening here is not it.
                self.page_open.auto = false;
                self.library.opening = None;
                self.park_arrival(scope, ParkedArtifact::Frame { frame, block });
            }
        }
    }

    /// A shared chat's text arrived: as [`Workspace::page_framed`].
    pub(super) fn chat_text_arrived(&mut self, chat: ChatText, cx: &mut Context<Self>) {
        match self.side.artifacts.land(&chat.path) {
            Landing::Unasked | Landing::Here { .. } => self.open_chat_text(chat, cx),
            Landing::Elsewhere { scope, .. } => {
                self.library.opening = None;
                self.park_arrival(scope, ParkedArtifact::Text(chat));
            }
        }
    }

    fn park_arrival(&mut self, scope: String, artifact: ParkedArtifact) {
        self.side.artifacts.park(scope, Parked { artifact, seen: None });
    }

    /// The shown scope asks Gateway for the artifact at Nexus UI's `path`, for the card [`Workspace::page_opening`]
    /// names: its answer is that scope's, wherever the person is then. The path is passed through, for the request.
    pub(super) fn artifact_requested(&mut self, path: String) -> String {
        self.side
            .artifacts
            .request(path.clone(), false, self.page_open.block.clone());
        path
    }

    /// Gateway did not open the artifact asked for last.
    pub(super) fn artifact_failed(&mut self) {
        self.side.artifacts.cancel();
    }

    /// The shown artifact's title, for tests.
    #[cfg(test)]
    pub(super) fn shown_artifact_title(&self) -> Option<&str> {
        self.page.as_ref().map(|panel| panel.title.as_ref())
    }

    /// Library's Open in session: the page on screen goes with the person to the session.
    pub(super) fn carry_artifact(&mut self) {
        self.side.artifacts.carry();
    }

    /// Keep the shown page loaded, hidden, if it is a version of a page; the oldest past [`KEPT_PAGES`] closes.
    pub(super) fn keep_shown_page(&mut self, cx: &mut Context<Self>) {
        let Some(mut panel) = self.page.take() else {
            return;
        };
        let Some(key) = panel.version_key.clone() else {
            return;
        };
        // A hidden page may finish opening while its events are filtered. Keep only pages already shown.
        if !panel.page_shown || !matches!(panel.content, Content::Web(_)) {
            return;
        }
        panel.loading = None;
        // A card and the Share popover are for the page on screen.
        panel.card = None;
        panel.share_shown = false;
        self.kept_pages.retain(|kept| kept.key != key);
        self.kept_pages.push(KeptPage {
            key,
            panel,
            at: Instant::now(),
        });
        if self.kept_pages.len() > KEPT_PAGES {
            self.kept_pages.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP_PAGE_FOR).await;
            let _ = this.update(cx, |this, _| this.drop_stale_pages());
        })
        .detach();
    }

    fn drop_stale_pages(&mut self) {
        self.kept_pages.retain(|kept| kept.at.elapsed() < KEEP_PAGE_FOR);
    }

    /// Close every kept page: they are another sign-in's.
    pub(super) fn drop_kept_pages(&mut self) {
        self.kept_pages.clear();
        self.side.artifacts.clear();
        self.page_open.versions.clear();
    }

    /// Note the version `key` (`page@version`) names as one the stepper can reach.
    fn saw_page_version(&mut self, key: Option<&str>) {
        if let Some((page, version)) = key.and_then(|key| key.rsplit_once('@'))
            && let Ok(version) = version.parse()
        {
            self.page_open.versions.saw(page, version);
        }
    }

    /// Show the kept page `key` (`page@version`) again, in place of the shown one. False when none is kept.
    pub(super) fn show_kept_page(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.drop_stale_pages();
        let Some(at) = self.kept_pages.iter().position(|kept| kept.key == key) else {
            return false;
        };
        let KeptPage { mut panel, .. } = self.kept_pages.remove(at);
        self.saw_page_version(Some(key));
        self.keep_shown_page(cx);
        if let Some(block) = self.page_open.block.take() {
            panel.block = Some(block);
        }
        self.page_open.auto = false;
        self.library.opening = None;
        // The version is as it was; its comments may not be.
        if let Some((rail, _)) = &panel.comments {
            rail.update(cx, |rail, cx| rail.reload(cx));
        }
        self.page = Some(panel);
        self.note_session_page();
        self.find_page_item(cx);
        self.side.page_replaced();
        crate::measure::page_mark("view");
        crate::measure::page_mark("usable");
        cx.notify();
        true
    }
    /// Show `frame` in the Workbench's Artifacts tab, replacing what was there.
    pub(super) fn open_page(&mut self, frame: PageFrame, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_automatic_page(&frame.path, window.is_window_active()) {
            self.page_open.stop();
            cx.notify();
            return;
        }
        // A version shown lately is still loaded: it shows again as it was, and Gateway's new address goes unused.
        if let Some(key) = &frame.version_key
            && self.show_kept_page(key, cx)
        {
            return;
        }
        // `page@version` (`gateway::version_key`): page ids have no `@`.
        let page_id = frame
            .version_key
            .as_deref()
            .and_then(|key| key.rsplit_once('@'))
            .map(|(page, _)| page.to_string());
        // Another version of the page on screen opens where the reader is, so a version the agent writes keeps the
        // zoom, the pan or the slide.
        let same_page = self
            .page
            .as_mut()
            .filter(|shown| page_id.is_some() && shown.page_id == page_id);
        let kept_view = same_page.as_ref().and_then(|shown| shown.view.clone());
        // Its last picture shows while the new version opens, in place of the loading outline.
        let previous_key = same_page.as_ref().and_then(|shown| shown.version_key.clone());
        // The comments stay as the reader had them: the same list, the card open on it, and Nexus's conversations.
        let kept = same_page.map(KeptComments::take).unwrap_or_default();
        let source = PageSource {
            host: page_host(&frame.url),
            url: kept_view
                .as_deref()
                .map_or_else(|| frame.url.clone(), |hash| page_canvas::with_view(&frame.url, hash)),
            mint: frame.mint.clone(),
            report_id: page_id.clone(),
            version_key: frame.version_key.clone(),
            // The page, by its Nexus UI address (one for all its versions), for the open-in-full-view-once rule; and
            // whether the app opened it on its own, beside a running chat.
            key: if frame.path.is_empty() {
                frame.url.clone()
            } else {
                frame.path.clone()
            },
            auto: std::mem::take(&mut self.page_open.auto),
            previous_key,
        };
        self.saw_page_version(frame.version_key.as_deref());
        let (view, loading, title) = self.page_view(&source, window, cx);
        let link = (!frame.path.is_empty()).then(|| format!("{}{}", self.gateway.site_url(), frame.path));
        let version = shown_version(frame.version_key.as_deref());
        let KeptComments { list, card, shown } = kept;
        let comments = match list {
            Some((rail, heard)) => {
                rail.update(cx, |rail, cx| rail.set_version(version, cx));
                Some((rail, heard))
            }
            None => page_id
                .clone()
                .and_then(|page| self.page_comments_rail(page, version, window, cx)),
        };
        let comments_shown = shown && comments.is_some();
        self.keep_shown_page(cx);
        let named = frame.title.as_deref().is_some_and(|title| !title.trim().is_empty());
        let comment_mode = comments.is_some() && page_id.as_deref().is_some_and(crate::paths::comment_mode);
        let comments_seen = page_id.as_deref().and_then(crate::paths::comments_seen);
        self.page = Some(PagePanel {
            title: frame.title.filter(|_| named).unwrap_or_else(|| "Page".into()).into(),
            link,
            content: Content::Web(view),
            block: self.page_open.block.take(),
            version_key: frame.version_key,
            page_id,
            view: kept_view,
            opened_row: self.library.opening.take(),
            item: None,
            shared: false,
            board_pending: None,
            board_busy: None,
            board_error: None,
            named,
            loading: Some(loading),
            page_shown: false,
            source: Some(source),
            retried: false,
            comments,
            comments_shown,
            selection: None,
            card,
            comment_mode,
            comments_seen,
            pin_preview: None,
            share: None,
            share_shown: false,
            _title: Some(title),
        });
        self.note_session_page();
        if let Some(panel) = &self.page
            && let Some((rail, _)) = &panel.comments
        {
            let (rail, title) = (rail.clone(), panel.title.to_string());
            self.hand_comments_agent(rail, title, cx);
        }
        self.find_page_item(cx);
        self.side.page_replaced();
        crate::measure::page_mark("view");
        cx.notify();
    }

    /// One try of `page`: a new web view on its address, behind the loading outline, whose failure is reported and
    /// handled ([`Workspace::page_failed`]).
    fn page_view(
        &mut self,
        page: &PageSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<WebView>, Entity<PageLoading>, Subscription) {
        let view = cx.new(|cx| {
            let mut view = WebView::with_startup(&page.url, page_canvas::STARTUP, window, cx);
            // No engine white and no blank startup document: the loading outline shows until the page drew.
            view.veil();
            // The version as it last looked shows while it opens; a new version has no picture yet.
            if let Some(key) = &page.version_key {
                view.keep_snapshot(key, cx);
            }
            // A version it never showed: the one before it shows instead, so the page does not blank out.
            if let Some(previous) = page.previous_key.as_deref().filter(|_| !view.has_placeholder()) {
                view.show_snapshot_of(previous);
            }
            view
        });
        let poster = view.read(cx).has_placeholder();
        let loading = cx.new(|_| PageLoading::new(poster));
        let key = page.key.clone();
        let auto = page.auto;
        let loaded = Arc::new(AtomicBool::new(false));
        let reported = Arc::new(AtomicBool::new(false));
        let host = page.host.clone();
        let report_id = page.report_id.clone();
        let loaded_on_event = loaded.clone();
        let reported_on_event = reported.clone();
        let host_on_event = host.clone();
        let id_on_event = report_id.clone();
        let view_id = view.entity_id();
        let title = cx.subscribe_in(
            &view,
            window,
            move |this, source, event: &WebEvent, window, cx| match event {
                _ if !track_page_event(
                    event,
                    source.read(cx).address().as_deref(),
                    this.page.as_ref().is_some_and(|panel| panel.shows(source)),
                    &loaded_on_event,
                ) => {}
                WebEvent::TitleChanged(title) => {
                    if let Some(panel) = &mut this.page
                        && takes_document_title(panel.named, title)
                        && panel.title.as_ref() != title.as_str()
                    {
                        panel.title = title.clone().into();
                        cx.notify();
                    }
                }
                // The page drew: the outline fades out over it, then goes.
                WebEvent::Shown => {
                    // A doc marks its passages once it drew.
                    this.draw_comments_in_page(cx);
                    if let Some(panel) = &mut this.page {
                        panel.page_shown = true;
                        if let Some(loading) = panel.loading.clone() {
                            loading.update(cx, |loading, cx| loading.leave(cx));
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(crate::motion::UI).await;
                                // Fails only when the window closed meanwhile: then there is nothing to clear.
                                this.update(cx, |this, cx| {
                                    if let Some(panel) = &mut this.page
                                        && panel.loading.as_ref() == Some(&loading)
                                    {
                                        panel.loading = None;
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .detach();
                        }
                        cx.notify();
                    }
                }
                WebEvent::Cdp(message) => match page_canvas::parse(message) {
                    Some(Message::FullView) => {
                        this.side.toggle_page_full();
                        cx.notify();
                    }
                    Some(Message::Escape) => this.page_escape(cx),
                    Some(Message::Ready(kind)) => {
                        // A design zooms with a touchpad pinch; a deck does not take one.
                        source.update(cx, |view, _| view.set_pinch_zoom(kind == Kind::Design));
                        // A new canvas starts with no pins.
                        this.draw_comments_in_page(cx);
                        // As Nexus UI: the page's once is used up on its first ready, even if it is in full view already.
                        if page_canvas::first_full_view(&key, auto) && !this.side.page_full() {
                            this.side.toggle_page_full();
                            cx.notify();
                        }
                    }
                    // Only staged: the ask runs on a click in the bar, never on the page's word alone. The question on
                    // screen stays until the person answers it.
                    Some(Message::Board { ask, board }) => {
                        if let Some(panel) = &mut this.page {
                            panel.board_error = None;
                            panel.board_pending.get_or_insert((ask, board));
                            cx.notify();
                        }
                    }
                    // Kept for the next version: nothing on screen changes.
                    Some(Message::View(hash)) => {
                        if let Some(panel) = &mut this.page {
                            panel.view = Some(hash);
                        }
                    }
                    Some(
                        message @ (Message::Pin { .. }
                        | Message::PinCancel
                        | Message::OpenThread(..)
                        | Message::Selection(_)
                        | Message::QuotePick(..)
                        | Message::PinHover(..)
                        | Message::PinLeave(_)),
                    ) => this.page_comment_message(message, window, cx),
                    None => {}
                },
                WebEvent::LoadFailed(status) if !reported_on_event.swap(true, Ordering::Relaxed) => {
                    this.report_frame_failure(
                        if status.is_some() { "http" } else { "error" },
                        *status,
                        host_on_event.clone(),
                        id_on_event.clone(),
                        cx,
                    );
                    // After this event: the next try replaces the view that sent it.
                    let status = *status;
                    cx.defer_in(window, move |this, window, cx| {
                        this.page_failed(view_id, status, window, cx)
                    });
                }
                // The address and popups are for a session's browser, which the panel is not.
                _ => {}
            },
        );
        // Slow: a page that drew but never finished loading shows; one that has not drawn says it is still loading.
        let slow_view = view.downgrade();
        let slow_loading = loading.downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(page_loading::SLOW_AFTER).await;
            // Fails only when the page closed meanwhile: then it is not slow.
            slow_view.update(cx, |view, cx| view.reveal_if_drawn(cx)).ok();
            slow_loading.update(cx, |loading, cx| loading.set_slow(cx)).ok();
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LOAD_TIMEOUT).await;
            // Fails only when the window closed meanwhile.
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(panel) = this.page.as_ref().filter(|panel| panel.shows_id(view_id)) else {
                    return;
                };
                if !loaded.load(Ordering::Relaxed) && !reported.swap(true, Ordering::Relaxed) {
                    // A page that drew stays, however long it takes to finish; one that drew nothing failed.
                    let drew = panel.page_shown;
                    this.report_frame_failure("timeout", None, host, report_id, cx);
                    if !drew {
                        this.page_failed(view_id, None, window, cx);
                    }
                }
            });
        })
        .detach();
        (view, loading, title)
    }

    /// The open page's try in `view` failed (`status` when the host answered one): load it again, once, or say so.
    fn page_failed(&mut self, view: EntityId, status: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.page.as_mut().filter(|panel| panel.shows_id(view)) else {
            return;
        };
        match after_failure(status, panel.retried) {
            AfterFailure::Keep => {}
            AfterFailure::Retry => {
                panel.retried = true;
                self.load_page_again(window, cx);
            }
            AfterFailure::Explain => {
                panel.fail();
                cx.notify();
            }
        }
    }

    /// Try again, on the failure card.
    fn retry_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            &self.page,
            Some(PagePanel {
                content: Content::Failed,
                ..
            })
        ) {
            self.load_page_again(window, cx);
        }
    }

    /// Load the open page again in a new web view; first a fresh signed address from Gateway when its own expired.
    fn load_page_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(panel) = &mut self.page else { return };
        let Some(source) = panel.source.clone() else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let Some(mint) = source.mint.clone().filter(|_| expired(&source.url, now)) else {
            return self.show_page_try(source, window, cx);
        };
        // Only the outline, while Gateway signs it again.
        panel.content = Content::Pending;
        panel.loading = Some(cx.new(|_| PageLoading::new(false)));
        panel.page_shown = false;
        panel._title = None;
        cx.notify();
        let request = account_gateway.request(Verb::Get, mint, None);
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            // Fails only when the window closed meanwhile.
            let _ = this.update_in(cx, |this, window, cx| {
                // A page opened since is not this one.
                let Some(panel) = this.page.as_mut().filter(|panel| {
                    matches!(panel.content, Content::Pending)
                        && panel.source.as_ref().is_some_and(|now| now.url == source.url)
                }) else {
                    return;
                };
                match answer.ok().and_then(|answer| crate::model::text(&answer, "url")) {
                    Some(url) => {
                        let source = PageSource { url, ..source };
                        panel.source = Some(source.clone());
                        this.show_page_try(source, window, cx);
                    }
                    None => {
                        panel.fail();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Show a new try of the open page, `source`, in place of what it shows.
    fn show_page_try(&mut self, source: PageSource, window: &mut Window, cx: &mut Context<Self>) {
        let (view, loading, title) = self.page_view(&source, window, cx);
        if let Some(panel) = &mut self.page {
            panel.content = Content::Web(view);
            panel.loading = Some(loading);
            panel.page_shown = false;
            panel._title = Some(title);
        }
        cx.notify();
    }

    fn report_frame_failure(
        &self,
        kind: &'static str,
        status: Option<u16>,
        host: Option<String>,
        artifact_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !nexus_desktop_core::usage::allowed() {
            return;
        }
        let Some(gateway) = self.account_gateway() else { return };
        let body = json!({"failures": [{
            "surface": "subdomain", "kind": kind, "app": "desktop-gpui", "appVersion": crate::channel::VERSION,
            "browser": "chrome", "host": host, "artifactId": artifact_id, "status": status
        }]});
        let request = gateway.request(Verb::Post, nexus_client::diagnostics::FRAME_FAILURES.into(), Some(body));
        cx.spawn(async move |_, _| {
            let _ = request.await;
        })
        .detach();
    }

    /// Show a shared chat's Markdown in the Workbench's Artifacts tab, replacing what was there.
    pub(super) fn open_chat_text(&mut self, chat: ChatText, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextViewState::markdown(crate::library::without_front_matter(&chat.markdown), cx));
        self.page = Some(PagePanel {
            title: chat.title.into(),
            link: Some(format!("{}{}", self.gateway.site_url(), chat.path)),
            content: Content::Text(text, ScrollHandle::new()),
            block: None,
            version_key: None,
            page_id: None,
            view: None,
            opened_row: self.library.opening.take(),
            item: None,
            shared: false,
            board_pending: None,
            board_busy: None,
            board_error: None,
            named: true,
            loading: None,
            page_shown: true,
            source: None,
            retried: false,
            comments: None,
            comments_shown: false,
            selection: None,
            card: None,
            comment_mode: false,
            comments_seen: None,
            pin_preview: None,
            share: None,
            share_shown: false,
            _title: None,
        });
        self.find_page_item(cx);
        self.side.page_replaced();
        cx.notify();
    }

    /// The comments rail for the page `page_id`, shown at `version`, and what the Workspace hears from it. None when
    /// signed out.
    fn page_comments_rail(
        &mut self,
        page_id: String,
        version: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<PageCommentsRail>, Subscription)> {
        let gateway = self.account_gateway()?;
        let rail = cx.new(|cx| PageCommentsRail::new(gateway, page_id, version, window, cx));
        let heard = cx.subscribe_in(&rail, window, |this, rail, event: &RailEvent, window, cx| {
            // Nexus's answer wrote a newer version: it opens in place, with the comments as they were.
            if let RailEvent::Wrote(page) = event {
                return this.open_page_block(page, true, cx);
            }
            if let RailEvent::Open(id) = event {
                return this.open_comment_card(CardOn::Thread(id.clone()), CardAt::List, window, cx);
            }
            let rail = rail.clone();
            let Some(panel) = this
                .page
                .as_mut()
                .filter(|panel| panel.comments.as_ref().is_some_and(|(shown, _)| *shown == rail))
            else {
                return;
            };
            match event {
                RailEvent::Close => panel.comments_shown = false,
                RailEvent::Focus(id) => {
                    let focus = serde_json::json!({ "nexusDesign": 1, "type": "focus", "id": id });
                    let scripts = vec![page_canvas::to_page(&focus), page_canvas::focus_quote(id)];
                    return this.run_in_page(scripts, cx);
                }
                _ => {
                    if !rail.read(cx).available() {
                        panel.comments_shown = false;
                    }
                    this.see_page_comments(cx);
                    this.draw_comments_in_page(cx);
                }
            }
            cx.notify();
        });
        Some((rail, heard))
    }

    /// The open page's comments: whether the header shows the Comments button, how many threads are open, and
    /// whether the rail shows. None for a page without comments for you.
    pub(super) fn page_comments_state(&self, cx: &App) -> Option<CommentsState> {
        let panel = self.page.as_ref()?;
        let (rail, _) = panel.comments.as_ref()?;
        let rail = rail.read(cx);
        let unread = rail
            .newest_from_others()
            .is_some_and(|newest| panel.comments_seen.as_deref() < Some(newest.as_str()));
        rail.available().then(|| CommentsState {
            open: rail.open_count(),
            shown: panel.comments_shown,
            mode: panel.comment_mode,
            unread,
        })
    }

    /// Run `scripts` in the open page, in order, for what they do: its answers are not read.
    fn run_in_page(&mut self, scripts: Vec<String>, cx: &mut Context<Self>) {
        let Some(PagePanel {
            content: Content::Web(view),
            ..
        }) = &self.page
        else {
            return;
        };
        view.update(cx, |view, _| {
            for script in scripts {
                drop(view.call("Runtime.evaluate", json!({ "expression": script })));
            }
        });
    }

    /// The open page's rail draws its threads in the page, in comment mode or not: a page that loaded or loaded again
    /// has none yet, and its mode is off.
    fn draw_comments_in_page(&mut self, cx: &mut Context<Self>) {
        let scripts = self.page_comment_scripts(cx);
        self.run_in_page(scripts, cx);
    }

    /// What [`Self::draw_comments_in_page`] runs: the mode first, then the threads' pins and marks.
    fn page_comment_scripts(&self, cx: &App) -> Vec<String> {
        let Some(panel) = self.page.as_ref() else {
            return Vec::new();
        };
        let Some((rail, _)) = panel.comments.as_ref() else {
            return Vec::new();
        };
        let rail = rail.read(cx);
        let mode = panel.comment_mode && rail.available();
        let mut scripts = vec![page_canvas::comment_mode(mode)];
        scripts.extend(rail.page_scripts(mode));
        scripts
    }

    /// A message about comments from the open page: a pin placed or dropped on a canvas, a thread's pin or passage
    /// clicked, or a doc's selection.
    fn page_comment_message(&mut self, message: Message, window: &mut Window, cx: &mut Context<Self>) {
        // A design's own Comment tool (C) places a pin with the mode off: the person is commenting, so the mode comes
        // on and the pins show.
        if matches!(message, Message::Pin { .. }) && self.page.as_ref().is_some_and(|panel| !panel.comment_mode) {
            self.toggle_page_comment_mode(cx);
        }
        let Some(panel) = &mut self.page else { return };
        let Some(rail) = panel.comments.as_ref().map(|(rail, _)| rail.clone()) else {
            return;
        };
        // A click's point opens the card there, as Claude comments in place; a page that sends none (an older canvas,
        // a key) opens the rail.
        match message {
            Message::Pin { pin, name, point } => {
                let anchor = Anchor::Pin { pin, name };
                match point {
                    Some(at) => {
                        rail.update(cx, |rail, cx| rail.pick_anchor(anchor, cx));
                        self.open_comment_card(CardOn::Draft, CardAt::Point(at.0, at.1), window, cx);
                    }
                    None => {
                        panel.comments_shown = true;
                        rail.update(cx, |rail, cx| rail.anchor_on(anchor, window, cx));
                    }
                }
            }
            Message::PinCancel => {
                rail.update(cx, |rail, cx| rail.drop_pin(cx));
                if panel
                    .card
                    .as_ref()
                    .is_some_and(|(card, _)| *card.read(cx).on() == CardOn::Draft)
                {
                    panel.card = None;
                }
            }
            Message::OpenThread(id, point) => {
                rail.update(cx, |rail, cx| rail.open_thread(id.clone(), cx));
                match point {
                    Some((x, y)) => self.open_comment_card(CardOn::Thread(id), CardAt::Point(x, y), window, cx),
                    None => panel.comments_shown = true,
                }
            }
            Message::Selection(selection) => panel.selection = selection,
            Message::QuotePick(anchor, (x, y)) => {
                panel.selection = None;
                rail.update(cx, |rail, cx| rail.pick_anchor(anchor, cx));
                self.open_comment_card(CardOn::Draft, CardAt::Under(x, y), window, cx);
            }
            // A pin's preview, unless its thread's card is open already.
            Message::PinHover(id, at) => {
                let open = panel
                    .card
                    .as_ref()
                    .is_some_and(|(card, _)| *card.read(cx).on() == CardOn::Thread(id.clone()));
                panel.pin_preview = (!open && rail.read(cx).thread(&id).is_some()).then_some((id, at));
            }
            Message::PinLeave(id) => {
                if panel.pin_preview.as_ref().is_some_and(|(shown, _)| *shown == id) {
                    panel.pin_preview = None;
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Esc from the page: it closes the card or the preview, then leaves comment mode, then full view.
    fn page_escape(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        if panel.card.take().is_some() || panel.pin_preview.take().is_some() {
            return cx.notify();
        }
        if panel.comment_mode {
            return self.toggle_page_comment_mode(cx);
        }
        if self.side.leave_page_full() {
            cx.notify();
        }
    }

    /// Turn comment mode on or off for the open page, and remember it for that page. Opening the list does not turn
    /// it on: only the header's bubble and Alt+C.
    pub(super) fn toggle_page_comment_mode(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        let Some((rail, _)) = panel.comments.as_ref().filter(|(rail, _)| rail.read(cx).available()) else {
            return;
        };
        let rail = rail.clone();
        panel.comment_mode = !panel.comment_mode;
        panel.pin_preview = None;
        panel.selection = None;
        if !panel.comment_mode {
            // A card on a point or a passage picked in the mode goes with it.
            if panel
                .card
                .as_ref()
                .is_some_and(|(card, _)| card.read(cx).at() != CardAt::List)
            {
                panel.card = None;
            }
            rail.update(cx, |rail, cx| rail.clear_anchor(cx));
        }
        if let Some(page) = &panel.page_id {
            crate::paths::save_comment_mode(page, panel.comment_mode);
        }
        self.see_page_comments(cx);
        self.draw_comments_in_page(cx);
        cx.notify();
    }

    /// The person sees the open page's comments (the list or comment mode is on): the unread dot goes until someone
    /// else writes again.
    fn see_page_comments(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        if !(panel.comments_shown || panel.comment_mode) {
            return;
        }
        let (Some((rail, _)), Some(page)) = (&panel.comments, &panel.page_id) else {
            return;
        };
        let Some(newest) = rail.read(cx).newest_from_others() else {
            return;
        };
        if panel.comments_seen.as_deref() < Some(newest.as_str()) {
            crate::paths::save_comments_seen(page, &newest);
            panel.comments_seen = Some(newest);
        }
    }

    /// A pin's preview: its thread's row, as the list draws it, beside the pin.
    fn render_pin_preview(&self, panel: &PagePanel, palette: Palette, cx: &App) -> Option<AnyElement> {
        let (id, (x, y)) = panel.pin_preview.as_ref()?;
        let (rail, _) = panel.comments.as_ref()?;
        let thread = rail.read(cx).thread(id)?;
        let row = v_flex()
            .debug_selector(|| "page-pin-preview".into())
            .w(px(comment_card::CARD_WIDTH))
            .p(px(12.))
            .gap(px(6.))
            .rounded(px(crate::tokens::radius::CARD))
            .floating_ground(crate::tokens::radius::CARD, palette.menu, true, &palette)
            .border_1()
            .border_color(palette.menu_ring())
            .shadow(palette.pop_drop())
            .children(comments_rail::row_parts(thread, div(), palette));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(
                    deferred(
                        anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .position(point(px(*x), px(*y)))
                            .child(div().px(px(8.)).child(row)),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// Open the comment card on `on`, at `at`, in place of one already open.
    fn open_comment_card(&mut self, on: CardOn, at: CardAt, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        let Some((rail, _)) = &panel.comments else { return };
        let (rail, title) = (rail.clone(), panel.title.clone());
        let card = cx.new(|cx| PageCommentCard::new(rail, on, at, title, window, cx));
        let closed = cx.subscribe(&card, |this, card, event: &CardEvent, cx| match event {
            CardEvent::Close => {
                if let Some(panel) = &mut this.page
                    && panel.card.as_ref().is_some_and(|(shown, _)| *shown == card)
                {
                    panel.card = None;
                    cx.notify();
                }
            }
        });
        panel.card = Some((card, closed));
        cx.notify();
    }

    /// The person clicked Comment over a doc's selection: the card opens under it on the passage.
    fn comment_on_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        let rail = panel.comments.as_ref().map(|(rail, _)| rail.clone());
        let (Some((anchor, (x, y))), Some(rail)) = (panel.selection.take(), rail) else {
            return;
        };
        rail.update(cx, |rail, cx| rail.pick_anchor(anchor, cx));
        self.open_comment_card(CardOn::Draft, CardAt::Point(x, y), window, cx);
    }

    /// Show the open page's comments, or hide them.
    pub(super) fn toggle_page_comments(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        let Some((rail, _)) = &panel.comments else { return };
        panel.comments_shown = !panel.comments_shown;
        if panel.comments_shown {
            rail.update(cx, |rail, cx| rail.reload(cx));
        }
        self.see_page_comments(cx);
        cx.notify();
    }

    /// The open page's Library item, for the header's title menu and Share.
    pub(super) fn page_item(&self) -> Option<&Row> {
        self.page.as_ref()?.item.as_ref()
    }

    /// The open page's address in Nexus UI, for the title menu's Open in browser when the Library has no item for it.
    pub(super) fn page_link(&self) -> Option<&str> {
        self.page.as_ref()?.link.as_deref()
    }

    /// The open page's id, when Gateway named it.
    pub(super) fn page_id(&self) -> Option<&str> {
        self.page.as_ref()?.page_id.as_deref()
    }

    /// The version of the open page on screen, when Gateway named it.
    pub(super) fn page_shown_version(&self) -> Option<u32> {
        shown_version(self.page.as_ref()?.version_key.as_deref())
    }

    /// Load the open page again, as it is now: the ⋯ menu's Reload.
    pub(super) fn reload_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_page_again(window, cx);
    }

    /// Whether the open page can load again: a shared chat, drawn here, cannot.
    pub(super) fn page_reloads(&self) -> bool {
        self.page.as_ref().is_some_and(|panel| panel.source.is_some())
    }

    /// Whether someone else can open the open page: Share then reads Shared.
    pub(super) fn page_shared(&self) -> bool {
        self.page.as_ref().is_some_and(|panel| panel.shared)
    }

    /// The open page's id when it is yours: Share and Export are for it.
    pub(super) fn page_owned(&self) -> Option<&str> {
        self.page_item()?.owned_page.as_deref()
    }

    /// The general access the Share popover read for the open page, for Share's icon; none until it read it.
    pub(super) fn page_share_general(&self, cx: &App) -> Option<Option<Audience>> {
        let (share, _) = self.page.as_ref()?.share.as_ref()?;
        share.read(cx).general()
    }

    /// Open the Share popover under Share, on `tab`, for a page of yours. It reads who has access each time it opens.
    pub(super) fn open_page_share(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.account_gateway() else {
            return;
        };
        let Some(id) = self.page_owned().map(str::to_string) else {
            return;
        };
        let Some(sharer) = self.org_scope.account(cx).map(|account| Sharer {
            name: account.name.clone(),
            email: account.email.clone(),
            org: if account.org_name.is_empty() {
                "your organization".into()
            } else {
                account.org_name.clone()
            },
            personal: account.personal,
            role: account.role.clone(),
        }) else {
            return;
        };
        let version = self.page_shown_version();
        let Some(panel) = &mut self.page else { return };
        let open = panel.share.as_ref().map(|(share, _)| share.clone());
        let share = match open {
            Some(share) => {
                share.update(cx, |share, cx| {
                    share.show(tab, cx);
                    if !share.busy {
                        share.load(cx);
                    }
                });
                share
            }
            None => {
                let page = SharedPage {
                    id,
                    title: panel.title.clone(),
                    version,
                    link: panel.link.clone(),
                };
                let share = cx.new(|cx| PageShare::new(gateway, page, sharer, tab, window, cx));
                let closed = cx.subscribe_in(
                    &share,
                    window,
                    |this, _, event: &PageShareEvent, window, cx| match event {
                        PageShareEvent::Close => this.close_page_share(window, cx),
                    },
                );
                panel.share = Some((share.clone(), closed));
                share
            }
        };
        panel.share_shown = true;
        let focus = share.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Close the Share popover: Esc, Close, or a click outside it.
    pub(super) fn close_page_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.page else { return };
        if !std::mem::take(&mut panel.share_shown) {
            return;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Where the open page's source is: your page's version on screen, or a share's text.
    pub(super) fn page_source_path(&self) -> Option<String> {
        if let Some(page) = self.page_owned() {
            let version = self
                .page_shown_version()
                .map_or_else(|| "latest".to_string(), |version| version.to_string());
            return Some(nexus_client::library::page_source(page, version));
        }
        self.page_item()?
            .artifact_id()
            .map(nexus_client::library::artifact_markdown)
    }

    /// The title menu's Copy source.
    pub(super) fn copy_page_source(&mut self, cx: &mut Context<Self>) {
        let (Some(gateway), Some(path)) = (self.account_gateway(), self.page_source_path()) else {
            return;
        };
        let request = gateway.text(path);
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            this.update(cx, |this, cx| {
                this.notice = Some(match answer {
                    Ok(source) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(source));
                        "Source copied.".into()
                    }
                    Err(error) => format!("Couldn't copy the source: {error}").into(),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Remix, on a page shared with you: Gateway copies the version it shows into a page of yours and opens a chat on
    /// the copy, and the app goes there. The bar under the header says it runs, or why it could not.
    pub(super) fn remix_page(&mut self, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(id) = self.page_item().and_then(Row::artifact_id).map(str::to_string) else {
            return;
        };
        let Some(panel) = &mut self.page else { return };
        if panel.board_busy.is_some() {
            return;
        }
        panel.board_error = None;
        panel.board_busy = Some("Making your copy…".into());
        let request = account_gateway.request(Verb::Post, nexus_client::library::artifact_remix(&id), None);
        fetch(cx, request, move |this, answer, cx| {
            let session = answer.and_then(|answer| {
                SessionSummary::from_json(&answer["session"])
                    .ok_or_else(|| "Gateway sent no chat for the copy.".to_string())
            });
            if let Some(panel) = this.page.as_mut().filter(|panel| panel.board_busy.is_some()) {
                panel.board_busy = None;
                panel.board_error = session.as_ref().err().cloned();
            }
            if let Ok(session) = session {
                this.open_board_chat(session, None, cx);
            }
        });
        cx.notify();
    }

    /// A session's card or switcher opened the open page: remember that session for the Library's Open in session.
    fn note_session_page(&mut self) {
        let Some(id) = self
            .page
            .as_ref()
            .filter(|panel| panel.block.is_some())
            .and_then(|panel| panel.page_id.clone())
        else {
            return;
        };
        self.note_page_origin(&id);
    }

    /// Find the open page's item in the Library's lists. A page the lists do not have yet (one a chat just made, or
    /// none read since sign-in) reads them again, and the item shows when they arrive (`library_loaded`).
    fn find_page_item(&mut self, cx: &App) {
        if self.refresh_page_item() {
            return;
        }
        if self
            .page
            .as_ref()
            .is_some_and(|panel| panel.opened_row.is_some() || panel.page_id.is_some())
        {
            self.reload_library(cx);
        }
    }

    /// Match the open page against the lists last read; true when it has an item.
    pub(super) fn refresh_page_item(&mut self) -> bool {
        let Some(panel) = &mut self.page else {
            return false;
        };
        let lists = match &self.library.lists {
            Some(Ok(lists)) => Some(lists),
            _ => None,
        };
        // A failed or pending read keeps the item already found.
        if let Some(lists) = lists {
            panel.item = lists
                .item_for(panel.opened_row.as_deref(), panel.page_id.as_deref())
                .cloned();
            panel.shared = panel.item.as_ref().is_some_and(|item| lists.shared(item));
        }
        panel.item.is_some()
    }

    /// Close the page and its Artifacts tab: the Workbench shows another tool, or closes when none is open.
    pub(super) fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tool(Tool::Artifacts, window, cx);
    }

    /// Whether the page has the keys: its Esc is then the page's, and a canvas says when it has nothing to clear.
    pub(super) fn page_focused(&self, window: &Window, cx: &App) -> bool {
        matches!(&self.page, Some(PagePanel { content: Content::Web(view), .. })
            if view.focus_handle(cx).contains_focused(window, cx))
    }

    /// The page in full view, or the Workbench back beside the session.
    pub(super) fn toggle_page_full_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.is_none() {
            return;
        }
        if self.side.toggle_page_full() {
            // The composer is hidden: the keys go to the Workbench, so Esc leaves full view.
            window.focus(&self.focus, cx);
        } else if !self.side_terminal_focused(window, cx) {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(super) fn on_toggle_page_full_view(
        &mut self,
        _: &TogglePageFullView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_page_full_view(window, cx);
    }

    /// Alt+C: the open page's comment mode, while the page is on screen (on Artifacts, or read from the Library).
    pub(super) fn on_toggle_page_comment_mode(
        &mut self,
        _: &TogglePageCommentMode,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side_tool() == Tool::Artifacts || self.library_reading() {
            self.toggle_page_comment_mode(cx);
        }
    }

    /// The person confirmed the board ask in the bar: Gateway opens a chat of theirs on the page (Nexus UI's
    /// `askNexusOnBoard`), and the app goes there. Gateway refuses a page that is not theirs.
    fn ask_board(&mut self, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(panel) = &mut self.page else { return };
        if panel.board_busy.is_some() {
            return;
        }
        let Some((ask, board)) = panel.board_pending.take() else {
            return;
        };
        let Some(page_id) = panel.page_id.clone() else {
            // Only a page opened by address (`NEXUS_WEB_URL`) has none.
            panel.board_error = Some("Gateway did not name this page, so Nexus can't change it from here.".into());
            return cx.notify();
        };
        panel.board_busy = Some(ask.busy(&board));
        let path = nexus_client::library::page_boards_ask(&page_id);
        let body = json!({ "ask": ask.wire(), "board": board });
        let request = account_gateway.request(Verb::Post, path, Some(body));
        fetch(cx, request, move |this, answer, cx| {
            let asked = answer.and_then(|asked| {
                let session = SessionSummary::from_json(&asked["session"]);
                let instruction = crate::model::text(&asked, "instruction");
                session
                    .zip(instruction)
                    .ok_or_else(|| "Gateway sent no chat for it.".to_string())
            });
            // A page opened since keeps its own bar.
            if let Some(panel) = this
                .page
                .as_mut()
                .filter(|panel| panel.page_id.as_deref() == Some(page_id.as_str()))
            {
                panel.board_busy = None;
                panel.board_error = asked.as_ref().err().cloned();
            }
            if let Ok((session, instruction)) = asked {
                this.open_board_chat(session, Some(instruction), cx);
            }
        });
        cx.notify();
    }

    /// Open the new chat beside the page. A board ask sends its instruction as the first message.
    /// A remix opens its chat without sending a message.
    fn open_board_chat(&mut self, session: SessionSummary, instruction: Option<String>, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        self.side.leave_page_full();
        self.visit(Place::Chat(Some(session.clone())), cx);
        self.reset_chat(cx);
        self.moving = None;
        self.open_chat
            .edit_head(cx, |head| head.show(Some(session.id), session.title.into()));
        if let Some(instruction) = instruction {
            self.ask(instruction, Default::default(), cx);
        }
        account_gateway.list_sessions();
    }

    fn cancel_board_ask(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.page {
            panel.board_pending = None;
            panel.board_error = None;
            cx.notify();
        }
    }

    /// The board ask's bar under the header: running, the question with its action and Cancel, or what went wrong.
    fn render_board_bar(&self, panel: &PagePanel, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = h_flex()
            .flex_none()
            .px(px(12.))
            .py(px(8.))
            .gap(px(8.))
            .border_b_1()
            .border_color(palette.border)
            .text_size(px(13.))
            .text_color(palette.foreground);
        let line = |text: String| div().flex_1().min_w(px(0.)).child(text);
        if let Some(busy) = &panel.board_busy {
            return Some(
                bar.text_color(palette.muted)
                    .child(line(busy.clone()))
                    .into_any_element(),
            );
        }
        if let Some((ask, board)) = &panel.board_pending {
            let (question, action) = ask.confirm(board);
            return Some(
                bar.child(line(question))
                    .child(
                        ui::primary_button("page-board-ask", action, palette)
                            .on_click(cx.listener(|this, _, _, cx| this.ask_board(cx))),
                    )
                    .child(
                        ui::ghost_button("page-board-cancel", "Cancel", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_board_ask(cx))),
                    )
                    .into_any_element(),
            );
        }
        let error = panel.board_error.clone()?;
        Some(
            bar.child(line(error).text_color(palette.destructive))
                .child(
                    ui::ghost_button("page-board-dismiss", "Dismiss", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_board_ask(cx))),
                )
                .into_any_element(),
        )
    }

    /// The page and, while shown, its comments list: one popover over the page at its top right, the same in every
    /// Workbench width, as Claude's. Full view only gives the page more room. A thread opened from a row has its card
    /// beside the list.
    fn with_comments(
        &self,
        panel: &PagePanel,
        pane_width: f32,
        page: AnyElement,
        palette: Palette,
        cx: &App,
    ) -> AnyElement {
        let list = panel
            .comments
            .as_ref()
            .filter(|(rail, _)| panel.comments_shown && rail.read(cx).available())
            .map(|(rail, _)| rail.clone());
        let card = panel
            .card
            .as_ref()
            .filter(|(card, _)| card.read(cx).at() == CardAt::List)
            .map(|(card, _)| card.clone());
        if list.is_none() && card.is_none() {
            return page;
        }
        let inset = comments_rail::POPOVER_INSET;
        let width = list_width(pane_width);
        // The wrapper only places the popover: it has no hitbox, so the page below the popover keeps its clicks. The
        // popover takes the mouse, so a click in its field does not also reach the page, and it has the card's ground,
        // so the page does not read through it.
        let list = list.map(|rail| {
            div()
                .absolute()
                .top(px(inset))
                .bottom(px(inset))
                .right(px(inset))
                .w(px(width))
                .flex()
                .flex_col()
                .child(
                    div()
                        .debug_selector(|| "page-comments-list".into())
                        .flex()
                        .flex_col()
                        .max_h_full()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .rounded(px(crate::tokens::radius::MODAL))
                        .occlude()
                        .floating_ground(crate::tokens::radius::MODAL, palette.menu, true, &palette)
                        .border_1()
                        .border_color(palette.menu_ring())
                        .shadow(palette.pop_drop())
                        .child(rail),
                )
        });
        // Left of the list where the pane has room for both; over the page's left in a narrow one.
        let card = card.map(|card| {
            let left = (pane_width - inset - width - inset - comment_card::CARD_WIDTH).max(inset);
            div().absolute().top(px(inset)).left(px(left)).child(card)
        });
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(page)
            .children(list)
            .children(card)
            .into_any_element()
    }

    /// The open page under its header (`page_header.rs`), `header` tall, in a Workbench `pane_width` wide. On
    /// Artifacts the header's Full view replaces the Workbench's maximize.
    pub(super) fn render_page(
        &self,
        palette: Palette,
        header: f32,
        pane_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.page.as_ref()?;
        let narrow = pane_width < super::page_header::SHARE_LABEL_MIN_WIDTH;
        let share = self.render_page_share_popover(panel, header, pane_width, cx);
        let header = self.render_page_header(panel.title.clone(), header, narrow, palette, cx);
        let board_bar = self.render_board_bar(panel, palette, cx);
        Some(
            div()
                .relative()
                .size_full()
                .child(
                    v_flex()
                        .size_full()
                        .child(header)
                        .children(board_bar)
                        .child(self.with_comments(
                            panel,
                            pane_width,
                            self.render_page_content(panel, palette, cx),
                            palette,
                            cx,
                        )),
                )
                .children(share)
                .into_any_element(),
        )
    }

    /// The Share popover under the header, at its right, over a backdrop that closes it on a click anywhere else in
    /// the tab. The backdrop only catches the click: the page under it does not get it.
    fn render_page_share_popover(
        &self,
        panel: &PagePanel,
        header: f32,
        pane_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (share, _) = panel.share.as_ref().filter(|_| panel.share_shown)?;
        let inset = 8.;
        let width = super::page_share_view::WIDTH.min(pane_width - 2. * inset).max(0.);
        Some(
            div()
                .id("page-share-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_page_share(window, cx)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(header + 4.))
                        .bottom(px(inset))
                        .right(px(inset))
                        .w(px(width))
                        .flex()
                        .flex_col()
                        .child(share.clone()),
                )
                .into_any_element(),
        )
    }

    /// The page itself, by what it shows.
    fn render_page_content(&self, panel: &PagePanel, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match &panel.content {
            // The outline lies under the see-through page while it opens, and over it while it fades out.
            Content::Web(view) => {
                let (under, over) = loading_layers(panel.loading.as_ref(), panel.page_shown);
                let commentable = panel
                    .comments
                    .as_ref()
                    .is_some_and(|(rail, _)| rail.read(cx).available());
                // Under the selection's end, as the design's selection menu: the page's pixels are the view's.
                let comment = panel.selection.as_ref().filter(|_| commentable).map(|(_, (x, y))| {
                    div()
                        .absolute()
                        .left(px((x - 40.).max(8.)))
                        .top(px(y + 6.))
                        .occlude()
                        .child(
                            ui::primary_button("page-selection-comment", "Comment", palette)
                                .shadow_md()
                                .on_click(cx.listener(|this, _, window, cx| this.comment_on_selection(window, cx))),
                        )
                });
                let card = panel.card.as_ref().filter(|_| commentable).and_then(|(card, _)| {
                    let placed = match card.read(cx).at() {
                        // Beside the click or pin: 14 px right of it, or as far left of it where the window has no
                        // room on the right (the anchor switches sides, and the padding keeps the gap either way).
                        CardAt::Point(x, y) => anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .position(point(px(x), px(y - 10.)))
                            .child(div().px(px(14.)).child(card.clone())),
                        // 8 px under the selection's end, kept inside the window.
                        CardAt::Under(x, y) => anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .position(point(px((x - 40.).max(8.)), px(y + 8.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(card.clone()),
                        CardAt::List => return None,
                    };
                    Some(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .child(deferred(placed).with_priority(1)),
                    )
                });
                let preview = self.render_pin_preview(panel, palette, cx);
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .bg(palette.background)
                    .children(under)
                    .child(view.clone())
                    .children(over)
                    .children(comment)
                    .children(preview)
                    .children(card)
                    .into_any_element()
            }
            Content::Pending => div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .bg(palette.background)
                .children(panel.loading.clone())
                .into_any_element(),
            Content::Failed => {
                let host = panel.source.as_ref().and_then(|source| source.host.as_deref());
                let retry = ui::primary_button("page-retry", "Try again", palette)
                    .debug_selector(|| "page-retry".into())
                    .on_click(cx.listener(|this, _, window, cx| this.retry_page(window, cx)));
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .child(page_loading::failed(host, palette, retry))
                    .into_any_element()
            }
            Content::Media(media) => media.render(self.focus.clone(), palette),
            Content::Text(text, scroll) => div()
                .id("page-text")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(
                    div()
                        .px(px(20.))
                        .py(px(16.))
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .child(transcript::prose(
                            crate::external_link::text_view(text).selectable(true),
                            palette,
                        )),
                )
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod load_tests {
    use super::{AtomicBool, Ordering, WebEvent, loading_layers, takes_document_title, track_page_event};
    use crate::web::Loading;

    #[test]
    fn gateways_title_holds_over_the_documents() {
        // The recording: the header read the page's name, then "Page", the document's own <title>.
        assert!(!takes_document_title(true, "Page"));
        assert!(takes_document_title(false, "Exponential vs. polynomial growth"));
        assert!(!takes_document_title(false, "about:blank"));
        assert!(!takes_document_title(false, "  "));
    }

    #[test]
    fn the_outline_lies_under_the_page_until_it_shows_then_over_it() {
        assert_eq!(loading_layers(Some(&1), false), (Some(1), None));
        assert_eq!(loading_layers(Some(&1), true), (None, Some(1)));
        assert_eq!(loading_layers::<u8>(None, true), (None, None));
        assert_eq!(loading_layers::<u8>(None, false), (None, None));
    }

    fn loading(loading: bool) -> WebEvent {
        WebEvent::Loading(Loading {
            loading,
            back: false,
            forward: false,
        })
    }

    #[test]
    fn a_hidden_page_finishes_loading_without_visible_side_effects() {
        let loaded = AtomicBool::new(false);
        assert!(!track_page_event(
            &loading(false),
            Some("https://pages.test/document"),
            false,
            &loaded
        ));
        assert!(
            loaded.load(Ordering::Relaxed),
            "reopening this page must not report a timeout"
        );
        assert!(!track_page_event(
            &WebEvent::TitleChanged("Hidden".into()),
            None,
            false,
            &loaded
        ));
        assert!(!track_page_event(
            &WebEvent::LoadFailed(Some(502)),
            None,
            false,
            &loaded
        ));
        assert!(track_page_event(
            &WebEvent::TitleChanged("Shown".into()),
            None,
            true,
            &loaded
        ));
        assert!(loaded.load(Ordering::Relaxed));
    }

    #[test]
    fn blank_and_incomplete_loads_do_not_hide_a_real_timeout() {
        for (event, address) in [
            (loading(false), None),
            (loading(false), Some("about:blank")),
            (loading(true), Some("https://pages.test/document")),
        ] {
            let loaded = AtomicBool::new(false);
            assert!(track_page_event(&event, address, true, &loaded));
            assert!(!loaded.load(Ordering::Relaxed));
        }
        let loaded = AtomicBool::new(false);
        assert!(track_page_event(&WebEvent::LoadFailed(Some(502)), None, true, &loaded));
        assert!(!loaded.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
#[path = "page_retry_tests.rs"]
mod retry_tests;

#[cfg(test)]
#[path = "page_comments_e2e_tests.rs"]
mod comments_e2e_tests;

#[cfg(test)]
#[path = "page_comment_card_e2e_tests.rs"]
mod card_e2e_tests;

#[cfg(test)]
#[path = "page_comment_composer_e2e_tests.rs"]
mod composer_e2e_tests;

#[cfg(test)]
#[path = "page_comment_side_e2e_tests.rs"]
mod side_e2e_tests;

/// What runs Nexus for the open page's comments on this computer (`page_comments_nexus.rs`): the session the page was
/// opened from, this computer's commands, and how a session for the page starts when no session opened it.
impl Workspace {
    /// Hand the comments list `rail` of the open page (`title`) what runs Nexus for it.
    fn hand_comments_agent(&mut self, rail: Entity<PageCommentsRail>, title: String, cx: &mut Context<Self>) {
        let agent = self.comments_agent(title);
        rail.update(cx, |rail, cx| rail.set_agent(agent, cx));
    }

    fn comments_agent(&self, title: String) -> Option<super::page_comments::LocalAgent> {
        let origin = match self.page_origin() {
            Some(super::Place::Code(id)) => self.runs(id).map(|runs| (id.clone(), runs)),
            _ => None,
        };
        let here = self.runner.clone().map(super::runs::Runs::Here);
        if origin.is_none() && here.is_none() {
            return None;
        }
        Some(super::page_comments::LocalAgent {
            title,
            origin,
            here,
            start: self.page_session_start(),
        })
    }

    /// `wb_thread_create`'s arguments, without its text, for a session that holds a page's comment threads: in the
    /// empty workspace when there is one, else in the project New session shows, with its choices.
    fn page_session_start(&self) -> Option<serde_json::Value> {
        let here = |id: &str| {
            self.projects
                .iter()
                .find(|project| project.id == id && project.machine.is_none())
        };
        let project = self
            .projects
            .iter()
            .find(|project| project.empty_workspace && project.machine.is_none())
            .or_else(|| self.code_form.project.as_deref().and_then(here))
            .or_else(|| self.projects.iter().find(|project| project.machine.is_none()))?;
        let new = self.new_session(project.id.clone(), String::new(), Default::default());
        let args = nexus_workbench::api::CreateArgs {
            request_id: None,
            project_id: new.project_id,
            agent: new.agent.as_str().to_string(),
            model: new.model,
            permission_mode: new.permission_mode,
            effort: new.effort.map(|effort| effort.as_str().to_string()),
            via: new.via.as_str().to_string(),
            // A side chat does not open on a saved local provider's session.
            provider: None,
            text: String::new(),
            images: vec![],
            files: vec![],
            worktree: None,
            orchestration: None,
            name: None,
            fast: None,
        };
        serde_json::to_value(args).ok()
    }
}

#[cfg(test)]
#[path = "page_comment_mode_e2e_tests.rs"]
mod mode_e2e_tests;
