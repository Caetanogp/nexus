//! Mentions as pills: a picked session, file or folder stays in the message where it was typed, drawn as one inline
//! unit (gpui-kit's inline tokens). The token's text is what the message has always carried (`@src/app.ts`, `@src/`,
//! `[Fix the login](session:t_1)`), so sending and the shared core's reading are unchanged; the pill shows its label.
//! The caret steps over a pill, Backspace and undo take it whole, and copy gives its text.
//!
//! `spans` finds the mentions in any text, so a draft, a queued message or a dictation restored into the composer gets
//! its pills back (`content`), and a sent message draws them too, glyph and label (`display`, `shown_glyph`). A pill's hover card lies on the window's
//! floating ground (`glass.rs`) at the menu fill, so it follows the Transparency setting as the menus do.

use std::ops::Range;

use gpui_kit::component::input::{InlineToken, InlineTokenContext, InputContent};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_models::code_sessions::Status;
use nexus_desktop_ui::file_icons::FileIcon;
use nexus_desktop_ui::glass::FloatingGround;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip::Tip as _;

/// What a mention names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mentioned {
    Session(String),
    File(String),
    /// A folder's path with its slash.
    Folder(String),
}

impl Mentioned {
    /// The token's id: its kind and what it names.
    fn id(&self) -> String {
        match self {
            Mentioned::Session(id) => format!("session:{id}"),
            Mentioned::File(path) => format!("file:{path}"),
            Mentioned::Folder(path) => format!("folder:{path}"),
        }
    }

    pub fn of(token: &InlineToken) -> Option<Mentioned> {
        let (kind, value) = token.id().split_once(':')?;
        let value = value.to_string();
        match kind {
            "session" => Some(Mentioned::Session(value)),
            "file" => Some(Mentioned::File(value)),
            "folder" => Some(Mentioned::Folder(value)),
            _ => None,
        }
    }
}

/// One mention in a text: its bytes, what it names, and the pill's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub mentioned: Mentioned,
    pub label: String,
}

impl Span {
    pub fn token(&self, text: &str) -> InlineToken {
        InlineToken::new(self.mentioned.id(), text[self.range.clone()].to_string()).with_label(self.label.clone())
    }
}

/// The last part of a path, a folder's with its slash.
fn label_of(path: &str) -> String {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let name = &trimmed[trimmed.rfind('/').map_or(0, |slash| slash + 1)..];
    if path.ends_with('/') {
        format!("{name}/")
    } else {
        name.to_string()
    }
}

/// The session links in `text`: `[title](session:<id>)`, the title on one line with no brackets, the id letters,
/// digits, "_" or "-".
fn session_spans(text: &str) -> Vec<Span> {
    const LINK: &str = "](session:";
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(LINK) {
        let mid = from + found;
        let rest = &text[mid + LINK.len()..];
        let id_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(rest.len());
        let closes = rest[id_len..].starts_with(')');
        let open = text[..mid]
            .rfind(['[', ']', '\n'])
            .filter(|&at| text.as_bytes()[at] == b'[');
        match open {
            Some(open) if id_len > 0 && closes && mid > open + 1 => {
                let end = mid + LINK.len() + id_len + 1;
                spans.push(Span {
                    range: open..end,
                    mentioned: Mentioned::Session(rest[..id_len].to_string()),
                    label: text[open + 1..mid].to_string(),
                });
                from = end;
            }
            _ => from = mid + LINK.len(),
        }
    }
    spans
}

/// The paths in `text` as the "@" menu writes them (`mention_text`): `@path` or `@"a path"`, at the start or after
/// a space. A bare word with no "/" or "." (`@here`) is a name, not a path, and a trailing sentence mark is not part of
/// the path.
fn path_spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    for (at, _) in text.match_indices('@') {
        if text[..at].chars().next_back().is_some_and(|c| !c.is_whitespace()) {
            continue;
        }
        let after = &text[at + 1..];
        let (path, len) = if let Some(quoted) = after.strip_prefix('"') {
            let Some(close) = quoted
                .find(['"', '\n'])
                .filter(|&close| quoted[close..].starts_with('"'))
            else {
                continue;
            };
            (&quoted[..close], close + 2)
        } else {
            let word = &after[..after.find(char::is_whitespace).unwrap_or(after.len())];
            let path = word.trim_end_matches([',', ';', ':', '!', '?', ')', '.']);
            (path, path.len())
        };
        if path.is_empty() || !(path.contains('/') || path.contains('.')) {
            continue;
        }
        let mentioned = if path.ends_with('/') {
            Mentioned::Folder(path.to_string())
        } else {
            Mentioned::File(path.to_string())
        };
        spans.push(Span {
            range: at..at + 1 + len,
            label: label_of(path),
            mentioned,
        });
    }
    spans
}

/// Every mention in `text`, in order, none overlapping (a path inside a session link's title is not one).
pub fn spans(text: &str) -> Vec<Span> {
    let sessions = session_spans(text);
    let mut all: Vec<Span> = path_spans(text)
        .into_iter()
        .filter(|path| {
            !sessions
                .iter()
                .any(|link| link.range.start < path.range.end && path.range.start < link.range.end)
        })
        .chain(sessions.iter().cloned())
        .collect();
    all.sort_by_key(|span| span.range.start);
    all
}

/// The one mention `token` is, as a pick inserts it: None when it is not exactly one (a pull request number).
pub fn token_of(token: &str) -> Option<InlineToken> {
    match spans(token).as_slice() {
        [span] if span.range == (0..token.len()) => Some(span.token(token)),
        _ => None,
    }
}

/// `text` with its mentions as tokens, for a composer that draws pills.
pub fn content(text: &str) -> InputContent {
    let mut content = InputContent::new(text.to_string());
    for span in spans(text) {
        match content.clone().with_token(span.range.clone(), span.token(text)) {
            Ok(next) => content = next,
            Err(error) => log::warn!("mention pill dropped: {error}"),
        }
    }
    content
}

/// A pill's inner edge in a sent message: a narrow space that does not break, so the fill clears the label as the
/// composer's padding does.
const SHOWN_EDGE: &str = "\u{202F}";
/// The room a sent pill keeps for its glyph: two figure spaces (a digit's width each, about the icon and its gap),
/// which do not break, so the glyph stays on its label's line.
const SHOWN_GLYPH: &str = "\u{2007}\u{2007}";

/// A mention as a sent message draws it: the whole pill, the room its glyph sits in, and what it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownPill {
    pub range: Range<usize>,
    pub glyph: Range<usize>,
    pub mentioned: Mentioned,
}

/// `text` as a sent message shows it: each mention replaced by a pill of its label, with room for its glyph before
/// the label, as the composer drew it; and where each pill is now.
pub fn display(text: &str) -> (String, Vec<ShownPill>) {
    let mut shown = String::with_capacity(text.len());
    let mut pills = Vec::new();
    let mut from = 0;
    for span in spans(text) {
        shown.push_str(&text[from..span.range.start]);
        let start = shown.len();
        shown.push_str(SHOWN_EDGE);
        let glyph_start = shown.len();
        shown.push_str(SHOWN_GLYPH);
        let glyph = glyph_start..shown.len();
        // A pill is one unit, as in the composer: its label does not break at its spaces.
        shown.push_str(&span.label.replace(' ', "\u{A0}"));
        shown.push_str(SHOWN_EDGE);
        pills.push(ShownPill {
            range: start..shown.len(),
            glyph,
            mentioned: span.mentioned,
        });
        from = span.range.end;
    }
    shown.push_str(&text[from..]);
    (shown, pills)
}

/// A sent pill's glyph: the composer's, a session's dot without its live state (the message is history).
pub fn shown_glyph(mentioned: &Mentioned, palette: Palette) -> AnyElement {
    glyph(mentioned, None, palette)
}

/// The pill's glyph: a session's state dot, a file's type icon, a folder's icon.
fn glyph(mentioned: &Mentioned, status: Option<Status>, palette: Palette) -> AnyElement {
    match mentioned {
        Mentioned::Session(_) => {
            let dot = div().flex_none().size(px(7.)).rounded_full();
            match status {
                Some(Status::Running) => dot.bg(palette.working()),
                Some(Status::NeedsYou) => dot.bg(palette.waiting()),
                Some(Status::Failed) => dot.bg(palette.destructive),
                _ => dot.border_1().border_color(palette.faint),
            }
            .into_any_element()
        }
        Mentioned::File(path) => img(FileIcon::file(path).asset(palette.dark))
            .flex_none()
            .size(px(13.))
            .into_any_element(),
        Mentioned::Folder(path) => img(FileIcon::folder(path, false).asset(palette.dark))
            .flex_none()
            .size(px(13.))
            .into_any_element(),
    }
}

/// What a pill's hover card says: a file's or folder's full path, a session's title and project.
fn tip_lines(mentioned: &Mentioned, label: &str, project: Option<String>) -> (String, Option<String>) {
    match mentioned {
        Mentioned::Session(_) => (label.to_string(), project),
        Mentioned::File(path) | Mentioned::Folder(path) => (path.clone(), None),
    }
}

/// A pill's hover card: the menu fill on the floating ground, so it is solid on an opaque window and glass on a
/// see-through one.
struct PillTip {
    title: SharedString,
    sub: Option<SharedString>,
}

impl Render for PillTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<nexus_desktop_ui::palette::Theme>().0;
        v_flex()
            .relative()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .floating_ground(6., palette.menu, false, &palette)
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(12.))
            .text_color(palette.foreground)
            .child(div().font_family("Geist Mono").child(self.title.clone()))
            .children(self.sub.clone().map(|sub| div().text_color(palette.muted).child(sub)))
    }
}

/// A pill in a composer (the text box's token renderer): the label after its glyph, the selected ink and radius 6 of
/// the attachment chips, the line's height. A selected pill (Backspace's first press, or a selection over it) gets
/// the focus ring's color as its ring. `status` and `project` read a session's state and project when it is one.
pub fn pill(
    context: &InlineTokenContext,
    status: impl Fn(&str, &App) -> Option<(Status, String)>,
    cx: &mut App,
) -> AnyElement {
    let palette = cx.global::<nexus_desktop_ui::palette::Theme>().0;
    let token = context.token();
    let label: SharedString = token.label().clone();
    let Some(mentioned) = Mentioned::of(token) else {
        return div().child(label).into_any_element();
    };
    let (state, project) = match &mentioned {
        Mentioned::Session(id) => status(id, cx).map_or((None, None), |(state, project)| (Some(state), Some(project))),
        _ => (None, None),
    };
    let (title, sub) = tip_lines(&mentioned, &label, project);
    h_flex()
        .id(SharedString::from(format!(
            "pill-{}-{}",
            context.range().start,
            token.id()
        )))
        .h(context.line_height())
        .max_w(context.available_width().min(px(260.)))
        .px(px(6.))
        .gap(px(5.))
        .rounded(px(6.))
        .bg(palette.selected)
        .when(context.is_selected(), |pill| {
            pill.border_1().border_color(palette.foreground)
        })
        .text_color(palette.foreground)
        .cursor_pointer()
        .child(glyph(&mentioned, state, palette))
        .child(div().min_w(px(0.)).truncate().child(label))
        // The pill names its target short (a file's name); the card shows it whole.
        .tip_full_with(title.clone(), move |_, cx| {
            let (title, sub) = (title.clone().into(), sub.clone().map(Into::into));
            cx.new(|_| PillTip { title, sub }).into()
        })
        .into_any_element()
}

#[cfg(test)]
#[path = "pills_tests.rs"]
mod tests;
