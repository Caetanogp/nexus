//! How the project page looks (board P-PAGE): its head, its tabs and the pieces the tabs share: the lead line, the
//! list card and its rows, the side boxes, the quiet line, the failure box and the empty box. Each tab's body is its
//! own file.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::glyph;
use super::{ProjectPage, Tab, Target};
use crate::models::project_repo_base::shown_base;
use crate::palette::Palette;

/// The head's and the tabs' side padding.
const GUTTER: f32 = 28.;
/// The main column's width: a settings form's (`SettingsWidth::Form`).
pub(super) const COLUMN: f32 = crate::pages::ui::SETTINGS_COLUMN;
/// The column and its side together: a settings table's width (`SettingsWidth::Table`).
const WITH_SIDE: f32 = crate::pages::ui::PLACE_WIDTH - 2. * crate::pages::ui::PAGE_GUTTER;

impl Render for ProjectPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        // A Gateway project deleted from here, or gone from the list, closes its settings.
        if let Target::Gateway { id } = &self.target {
            let mode = self.mode.read(cx);
            let gone = mode.left_projects().iter().any(|left| &left.project.id == id)
                && mode
                    .gateway_projects()
                    .is_some_and(|listed| listed.projects.iter().all(|project| &project.id != id));
            if gone {
                cx.defer_in(window, |this, window, cx| this.close(window, cx));
            }
        }
        let body = match self.tab {
            Tab::General => self.render_general(palette, window, cx),
            Tab::Members => self.render_members(palette, cx),
            Tab::Setup => self.render_setup(palette, window, cx),
            Tab::Secrets => self.render_secrets(palette, cx),
            Tab::Instructions => self.render_instructions(palette, window, cx),
            Tab::Computer => self.render_computer(palette, cx),
        };
        let narrow = window.viewport_size().width / px(1.) < super::super::settings_results::NARROW_WIDTH;
        v_flex()
            .id("project-page")
            .debug_selector(|| "project-page".into())
            .key_context("ProjectPage")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.menu.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .min_w(px(0.))
            .text_color(palette.foreground)
            .child(self.render_head(palette, cx))
            .child(self.render_tabs(palette, cx))
            .child(
                div()
                    .id("project-page-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    // Gutters and room as a settings page's; each tab centres its own column (`body`, `column`).
                    .child(
                        div()
                            .w_full()
                            .px(super::super::settings_results::settings_gutter(narrow))
                            .pt(px(super::super::settings_results::SETTINGS_TOP))
                            .pb(px(64.))
                            .child(body),
                    ),
            )
            .children(self.render_dialog(palette, window, cx))
    }
}

impl ProjectPage {
    fn render_head(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut chips: Vec<AnyElement> = Vec::new();
        match &self.target {
            Target::Local { folder, .. } => {
                if let Some(folder) = folder {
                    chips.push(head_chip(Lucide::Folder, folder.clone(), palette).into_any_element());
                }
            }
            Target::Gateway { .. } => {
                if self.personal(cx) {
                    chips.push(head_chip(Lucide::User, "Only you".into(), palette).into_any_element());
                }
                let editable = self.admin(cx) && self.mode.read(cx).writes_on();
                let saved = self
                    .gateway_id()
                    .and_then(|id| self.mode.read(cx).page(id))
                    .map(|page| page.writes.bases.clone())
                    .unwrap_or_default();
                for (ix, repo) in self
                    .project(cx)
                    .map(|project| project.repos)
                    .unwrap_or_default()
                    .into_iter()
                    .enumerate()
                {
                    let text = match shown_base(&repo, &saved) {
                        Some(base) => format!("{} · {base}", repo.full_name),
                        None => repo.full_name.clone(),
                    };
                    let chip = head_chip(Lucide::GitBranch, text.into(), palette);
                    chips.push(if editable && repo.repo_key.is_some() {
                        chip.id(("project-repo-base", ix))
                            .debug_selector(move || format!("project-repo-base-{ix}"))
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette.foreground))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_base(repo.clone(), window, cx)))
                            .into_any_element()
                    } else {
                        chip.into_any_element()
                    });
                }
            }
        }
        let mode = self.mode.read(cx);
        let offline = mode.offline().then(|| {
            let at = mode.gateway_projects().map(|listed| listed.read_at_ms).unwrap_or(0);
            h_flex()
                .debug_selector(|| "project-page-offline".into())
                .flex_none()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(glyph(Lucide::WifiOff, palette.icon).size(px(14.)))
                .child(format!("Offline · as of {}", clock(at)))
        });
        h_flex()
            .px(px(GUTTER))
            .pt(px(20.))
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .max_w(px(360.))
                    .truncate()
                    .text_size(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child(self.name(cx)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .overflow_hidden()
                    .children(chips),
            )
            .children(offline)
            .child(
                div()
                    .id("project-page-close")
                    .debug_selector(|| "project-page-close".into())
                    .flex_none()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    .child(glyph(Lucide::X, palette.icon)),
            )
    }

    fn render_tabs(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, icon: Lucide, label: &'static str, which: Tab| {
            let on = self.tab == which;
            h_flex()
                .id(id)
                .debug_selector(move || id.into())
                .h(px(34.))
                .px(px(10.))
                .gap(px(6.))
                .mb(px(-1.))
                .border_b_2()
                .border_color(if on { palette.strong } else { transparent_black() })
                .text_size(px(13.5))
                .text_color(if on { palette.strong } else { palette.muted })
                .when(on, |tab| tab.font_weight(FontWeight::MEDIUM))
                .when(!on, |tab| {
                    tab.cursor_pointer().hover(|style| style.text_color(palette.foreground))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.open_tab(which, cx)))
                .child(glyph(icon, if on { palette.foreground } else { palette.icon }).size(px(14.)))
                .child(label)
        };
        h_flex()
            .px(px(GUTTER))
            .pt(px(16.))
            .gap(px(4.))
            .border_b_1()
            .border_color(palette.border)
            .child(tab("project-tab-general", Lucide::Settings, "General", Tab::General))
            .child(tab("project-tab-members", Lucide::Users, "Members", Tab::Members))
            .child(tab("project-tab-setup", Lucide::Wrench, "Setup", Tab::Setup))
            .child(tab("project-tab-secrets", Lucide::KeyRound, "Secrets", Tab::Secrets))
            .child(tab(
                "project-tab-instructions",
                Lucide::FileText,
                "Instructions",
                Tab::Instructions,
            ))
            // This computer is the person's own, apart from the project's tabs.
            .child(div().flex_1())
            .child(tab(
                "project-tab-computer",
                Lucide::Laptop,
                "This computer",
                Tab::Computer,
            ))
    }
}

/// A head chip: a repository, the folder, "Only you".
fn head_chip(icon: Lucide, text: SharedString, palette: Palette) -> Div {
    h_flex()
        .flex_none()
        .h(px(24.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.hover)
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(glyph(icon, palette.icon).size(px(12.)))
        .child(text)
}

/// A tab's lone column, centred in the pane at a settings form's width.
pub(super) fn column() -> Div {
    centred(v_flex())
}

/// `element` at most a settings form wide, centred in its parent: a whole tab's column, or a box that can stand in
/// for one (empty, failed, loading). Inside a column it only fills the column, as before.
pub(super) fn centred<E: Styled>(element: E) -> E {
    element.w_full().min_w(px(0.)).max_w(px(COLUMN)).mx_auto()
}

/// The body: the main column and, when given, the side, centred in the pane as a settings page is.
pub(super) fn body(column: impl IntoElement, side: Option<AnyElement>) -> Div {
    h_flex()
        .w_full()
        .max_w(px(if side.is_some() { WITH_SIDE } else { COLUMN }))
        .mx_auto()
        .items_start()
        .gap(px(32.))
        .child(
            v_flex()
                .w(px(COLUMN))
                .max_w_full()
                .flex_shrink_1()
                .min_w(px(0.))
                .child(column),
        )
        .children(side.map(|side| v_flex().flex_1().min_w(px(200.)).gap(px(12.)).child(side)))
}

/// Text in one run, its `true` parts in medium weight and the strong ink: "**3 members.** Members see …".
pub(super) fn rich(parts: &[(&str, bool)], palette: Palette) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (part, strong) in parts {
        let start = text.len();
        text.push_str(part);
        if *strong && !part.is_empty() {
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::MEDIUM),
                    color: Some(palette.foreground),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

/// The line over a list: what it holds in a sentence (bold first), and the tab's action after it.
pub(super) fn lead(bold: Option<String>, text: impl Into<SharedString>, palette: Palette) -> Div {
    let text: SharedString = text.into();
    let bold = bold.map(|bold| format!("{bold} ")).unwrap_or_default();
    h_flex().gap(px(12.)).mb(px(12.)).child(
        div()
            .flex_1()
            .min_w(px(0.))
            .text_size(px(13.))
            .line_height(px(19.5))
            .text_color(palette.muted)
            .child(rich(&[(&bold, true), (&text, false)], palette)),
    )
}

/// The card a list's rows sit in.
pub(super) fn list(rows: Vec<AnyElement>, palette: Palette) -> Div {
    let mut card = crate::pages::ui::card_frame(palette);
    for (ix, row) in rows.into_iter().enumerate() {
        card = card.child(
            div()
                .when(ix > 0, |row| row.border_t_1().border_color(palette.border))
                .child(row),
        );
    }
    card
}

/// A list row: its tile, a name over a quiet line, and what sits at its right.
pub(super) fn list_row(
    id: impl Into<SharedString>,
    tile: AnyElement,
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    mono: bool,
    palette: Palette,
) -> Stateful<Div> {
    let name: SharedString = name.into();
    let detail: SharedString = detail.into();
    let id: SharedString = id.into();
    h_flex()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .min_h(px(52.))
        .px(px(12.))
        .py(px(8.))
        .gap(px(12.))
        .text_size(px(13.5))
        .child(tile)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .when(mono, |name| {
                            name.font_family(crate::pages::ui::MONO).text_size(px(12.5))
                        })
                        .child(name),
                )
                .when(!detail.is_empty(), |text| {
                    text.child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(detail),
                    )
                }),
        )
}

/// A person's initials, or a team's icon, on a rounded square.
pub(super) fn avatar(name: &str, team: bool, palette: Palette) -> AnyElement {
    let tile = div()
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.selected)
        .text_size(px(11.))
        .font_family(crate::pages::ui::MONO)
        .text_color(palette.muted);
    if team {
        return tile
            .child(glyph(Lucide::Users, palette.icon).size(px(14.)))
            .into_any_element();
    }
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    tile.child(letters).into_any_element()
}

/// A box on the side: a title over a line.
pub(super) fn side_box(title: &str, text: impl Into<SharedString>, palette: Palette) -> AnyElement {
    v_flex()
        .px(px(14.))
        .py(px(12.))
        .gap(px(2.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.border)
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(palette.muted)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.foreground)
                .child(title.to_string()),
        )
        .child(text.into())
        .into_any_element()
}

/// A quiet note: a small icon and muted text.
pub(super) fn note(icon: Lucide, text: impl Into<SharedString>, palette: Palette) -> Div {
    h_flex()
        .items_start()
        .gap(px(8.))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(palette.faint)
        .child(div().pt(px(2.)).child(glyph(icon, palette.icon).size(px(14.))))
        .child(div().flex_1().min_w(px(0.)).child(text.into()))
}

/// A line on a soft fill: the unavailable line, who to ask. `bold` follows `text`.
pub(super) fn info_line(
    id: &'static str,
    icon: Lucide,
    text: impl Into<SharedString>,
    bold: Option<String>,
    actions: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    centred(h_flex())
        .id(id)
        .debug_selector(move || id.into())
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .mb(px(12.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.hover)
        .text_size(px(13.))
        .line_height(px(19.5))
        .text_color(palette.muted)
        .child(div().pt(px(2.)).child(glyph(icon, palette.icon).size(px(14.))))
        .child({
            let text: SharedString = text.into();
            let bold = bold.map(|bold| format!(" {bold}")).unwrap_or_default();
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().child(rich(&[(&text, false), (&bold, true)], palette)))
                .children(actions)
        })
}

/// A failure: a red ring, a bold first sentence, the rest, and its actions.
pub(super) fn failure(
    id: &'static str,
    bold: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .mb(px(12.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.status_failed.opacity(0.35))
        .bg(palette.status_failed.opacity(0.05))
        .text_size(px(13.))
        .line_height(px(19.5))
        .text_color(palette.muted)
        .child(
            div()
                .pt(px(2.))
                .child(glyph(Lucide::CircleAlert, palette.status_failed).size(px(14.))),
        )
        .child({
            let (bold, text): (SharedString, SharedString) = (bold.into(), text.into());
            let bold = format!("{bold} ");
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().child(rich(&[(&bold, true), (&text, false)], palette)))
                .children(actions)
        })
}

/// A row of small buttons under a line.
pub(super) fn actions(buttons: Vec<AnyElement>) -> AnyElement {
    h_flex().gap(px(8.)).mt(px(8.)).children(buttons).into_any_element()
}

/// A small button with an icon: secondary, or quiet (`ghost`).
pub(super) fn small_button(
    id: impl Into<SharedString>,
    icon: Option<Lucide>,
    text: impl Into<SharedString>,
    ghost: bool,
    enabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    let id: SharedString = id.into();
    let button = h_flex()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .flex_none()
        .h(px(26.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .when(!ghost, |button| {
            button.border_1().border_color(palette.border).bg(palette.raised)
        })
        .children(icon.map(|icon| glyph(icon, palette.icon).size(px(14.))))
        .child(text);
    if enabled {
        crate::pages::ui::focusable(button, palette)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
    } else {
        button.opacity(0.4)
    }
}

/// The primary small button, filled.
pub(super) fn primary_small(
    id: impl Into<SharedString>,
    icon: Option<Lucide>,
    text: impl Into<SharedString>,
    enabled: bool,
    palette: Palette,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    let id: SharedString = id.into();
    let button = h_flex()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .flex_none()
        .h(px(26.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.primary)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.primary_foreground)
        .children(icon.map(|icon| glyph(icon, palette.primary_foreground).size(px(14.))))
        .child(text);
    if enabled {
        crate::pages::ui::focusable(button, palette)
            .cursor_pointer()
            .hover(|style| style.opacity(0.9))
    } else {
        button.opacity(0.4)
    }
}

/// Nothing yet: a title, a line and its actions, in a quiet frame.
pub(super) fn empty_box(
    id: &'static str,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    centred(v_flex())
        .id(id)
        .debug_selector(move || id.into())
        .px(px(24.))
        .py(px(28.))
        .gap(px(4.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(palette.muted)
        .child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.foreground)
                .child(title.into()),
        )
        .child(text.into())
        .children(actions.map(|actions| div().mt(px(6.)).child(actions)))
}

/// Skeleton rows in a list card, while a list loads for the first time.
pub(super) fn skeleton_list(rows: usize, palette: Palette) -> Div {
    let widths = [0.38, 0.30, 0.44];
    let bar = |width: Length| div().h(px(10.)).w(width).rounded(px(5.)).bg(palette.hover);
    centred(v_flex())
        .debug_selector(|| "project-page-loading".into())
        .child(h_flex().mb(px(12.)).h(px(20.)).child(bar(px(280.).into())))
        .child(list(
            (0..rows)
                .map(|ix| {
                    h_flex()
                        .h(px(52.))
                        .px(px(12.))
                        .gap(px(12.))
                        .child(div().size(px(28.)).rounded(px(8.)).bg(palette.hover))
                        .child(bar(relative(widths[ix % 3]).into()))
                        .into_any_element()
                })
                .collect(),
            palette,
        ))
}

/// A time as the page says it: "2m ago", "3h ago", else "Nov 28".
pub(super) fn when(at: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(at) else {
        return String::new();
    };
    let minutes = (chrono::Utc::now() - at.with_timezone(&chrono::Utc))
        .num_minutes()
        .max(0);
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        _ => at.with_timezone(&chrono::Local).format("%b %-d").to_string(),
    }
}

/// A time of day, "10:42".
pub(super) fn clock(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// "Alice Admin or Bob Ortiz", "Alice, Bob or Carol".
pub(super) fn or_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn admins_are_named_with_or() {
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(super::or_list(&names(&["Alice"])), "Alice");
        assert_eq!(super::or_list(&names(&["Alice", "Bob"])), "Alice or Bob");
        assert_eq!(super::or_list(&names(&["A", "B", "C"])), "A, B or C");
    }
}
