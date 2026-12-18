//! The popup of a composer's menus (`.wb-slash`, v5): the slash menu's and the mention menu's. A group header over each
//! run of one group, then 30px rows of a glyph, the name, the hint in small mono on the right and an end mark. A note
//! row says why the list is empty, placeholder rows stand still while a folder's files are read, and a footer can name
//! the keys.
//!
//! The popup lies on the window's floating ground (`glass.rs`): solid on an opaque window, glass at the menu fill on a
//! see-through one, as every other floating box. Only the rows scroll; the ground and the footer stay.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_models::code_sessions::Status;
use nexus_desktop_ui::file_icons::FileIcon;
use nexus_desktop_ui::glass::FloatingGround;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::palette::Palette;

/// What a row is: a pick, a line of text, or a still placeholder while the list loads.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RowKind {
    #[default]
    Pick,
    Note,
    Placeholder,
}

/// One row of a composer menu (slash or mention): its group's label, glyph, name, and the hint after it.
#[derive(Clone, Default)]
pub struct MenuRow {
    pub group: &'static str,
    pub icon: Glyph,
    pub name: SharedString,
    /// The name's bytes that match what was typed: drawn strong.
    pub marks: Vec<Range<usize>>,
    pub hint: SharedString,
    /// After the hint, in the same small mono: a session's age, a folder's file count.
    pub end: SharedString,
    /// Tab opens it (a folder): a chevron ends the row.
    pub opens: bool,
    /// Can't be picked now: drawn at 60%.
    pub dim: bool,
    pub kind: RowKind,
    /// It landed while the menu was open: it fades in as it rises into place (`motion::arrive`).
    pub arrived: bool,
}

/// The line at a menu's foot: what is still being read, with a turning ring and the text shimmer, or a read that
/// failed, with an alert mark. Nothing shows once every read has answered.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuFoot {
    pub text: SharedString,
    pub loading: bool,
}

/// A menu row's glyph: a Lucide icon in the row's text color, a file's type icon in its own colors, or a session's state
/// as the sidebar's dot.
#[derive(Clone, Copy, Default)]
pub enum Glyph {
    #[default]
    None,
    Icon(Lucide),
    File(FileIcon),
    Status(Status),
}

impl From<Lucide> for Glyph {
    fn from(icon: Lucide) -> Self {
        Self::Icon(icon)
    }
}

/// How wide a menu is and which keys its footer names.
#[derive(Clone, Copy)]
pub struct MenuLook {
    pub width: f32,
    pub footer: &'static [(&'static str, &'static str)],
}

impl MenuLook {
    pub const SLASH: MenuLook = MenuLook {
        width: 300.,
        footer: &[],
    };
    pub const MENTION: MenuLook = MenuLook {
        width: 380.,
        footer: &[("↵", "Insert"), ("Tab", "Open folder"), ("Esc", "Close")],
    };
}

/// The child index of row `active` in a menu's list, its group headers counted (a header starts each run of rows of
/// one group).
pub fn menu_row_child<G: PartialEq>(groups: impl Iterator<Item = G>, active: usize) -> usize {
    let mut child = 0;
    let mut last = None;
    for (ix, group) in groups.enumerate() {
        if last.as_ref() != Some(&group) {
            child += 1;
            last = Some(group);
        }
        if ix == active {
            return child;
        }
        child += 1;
    }
    child
}

/// The dot a session's state shows as in the sidebar: filled while it works, waits on the person or failed, a ring
/// when idle. Red only for a real failure.
fn status_dot(status: Status, palette: Palette) -> AnyElement {
    let dot = div().flex_none().size(px(7.)).mx(px(3.5)).rounded_full();
    match status {
        Status::Running => dot.bg(palette.working()),
        Status::NeedsYou => dot.bg(palette.waiting()),
        Status::Failed => dot.bg(palette.destructive),
        Status::Background | Status::BackgroundUnread => dot.border_1().border_color(palette.working()),
        Status::Idle | Status::Scheduled | Status::ScheduledUnread => dot.border_1().border_color(palette.faint),
    }
    .into_any_element()
}

fn glyph(icon: Glyph, on: bool, palette: Palette) -> Option<AnyElement> {
    Some(match icon {
        Glyph::None => return None,
        Glyph::Icon(icon) => Icon::new(icon)
            .size(px(14.))
            .text_color(if on { palette.foreground } else { palette.icon })
            .into_any_element(),
        Glyph::File(icon) => img(icon.asset(palette.dark))
            .flex_none()
            .size(px(14.))
            .into_any_element(),
        Glyph::Status(status) => status_dot(status, palette),
    })
}

/// The name, its matched letters strong.
fn name(row: &MenuRow, palette: Palette) -> StyledText {
    let strong = HighlightStyle {
        color: Some(palette.foreground),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(row.name.clone()).with_highlights(row.marks.iter().map(|range| (range.clone(), strong)))
}

fn placeholder(palette: Palette) -> Div {
    let bar = |w: f32| div().h(px(9.)).w(px(w)).rounded(px(4.)).bg(palette.selected);
    h_flex()
        .h(px(30.))
        .flex_none()
        .px(px(8.))
        .gap(px(8.))
        .child(div().size(px(14.)).rounded(px(3.)).bg(palette.selected))
        .child(bar(120.))
        .child(bar(72.))
}

fn footer(keys: &[(&'static str, &'static str)], palette: Palette) -> Div {
    h_flex()
        .px(px(13.))
        .pt(px(4.))
        .pb(px(9.))
        .gap(px(14.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .children(keys.iter().map(|(key, label)| {
            h_flex()
                .gap(px(5.))
                .child(
                    div()
                        .px(px(4.))
                        .rounded(px(4.))
                        .bg(palette.selected)
                        .font_family("Geist Mono")
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child(*key),
                )
                .child(*label)
        }))
}

fn foot_line(id: &'static str, foot: MenuFoot, palette: Palette) -> Div {
    let line = h_flex()
        .px(px(13.))
        .pt(px(4.))
        .pb(px(9.))
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(palette.faint);
    if foot.loading {
        line.child(nexus_desktop_ui::motion::loader(
            SharedString::from(format!("{id}-loader")),
            px(12.),
            palette.muted,
        ))
        .child(nexus_desktop_ui::motion::shimmer(
            format!("{id}-reading"),
            foot.text,
            palette.faint,
            palette.foreground,
        ))
    } else {
        line.text_color(palette.muted)
            .child(Icon::new(Lucide::CircleAlert).size(px(12.)).text_color(palette.icon))
            .child(foot.text)
    }
}

/// A composer menu: `look.width` wide, the menu fill on the floating ground and the pop shadow, the rows (at most
/// 320px, then they scroll) and the footer. Above the composer, or below a new session's. A press on a pick calls
/// `pick` with its index. It rises from the composer (or drops toward a new session's box) and leaves the same way, as
/// `phase` says.
#[allow(clippy::too_many_arguments)]
pub fn render_menu<T: 'static>(
    id: &'static str,
    scroll: &ScrollHandle,
    rows: Vec<MenuRow>,
    active: usize,
    below: bool,
    phase: nexus_desktop_ui::motion::Phase,
    palette: Palette,
    look: MenuLook,
    pick: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> AnyElement {
    render_menu_with(id, scroll, rows, active, below, phase, palette, look, None, pick, cx)
}

/// [`render_menu`] with a line at its foot ([`MenuFoot`]) while its list is still being read.
#[allow(clippy::too_many_arguments)]
pub fn render_menu_with<T: 'static>(
    id: &'static str,
    scroll: &ScrollHandle,
    rows: Vec<MenuRow>,
    active: usize,
    below: bool,
    phase: nexus_desktop_ui::motion::Phase,
    palette: Palette,
    look: MenuLook,
    foot: Option<MenuFoot>,
    pick: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> AnyElement {
    let pick = Rc::new(pick);
    let mut list = v_flex()
        .id(SharedString::from(format!("{id}-rows")))
        .track_scroll(scroll)
        .max_h(px(320.))
        .overflow_y_scroll()
        .p(px(5.));
    let mut group = None;
    for (ix, row) in rows.into_iter().enumerate() {
        if group != Some(row.group) {
            // No rule between the groups (no hairlines): the gap says it.
            list = list.child(
                div()
                    .px(px(8.))
                    .pt(px(if group.is_some() { 14. } else { 8. }))
                    .pb(px(4.))
                    .text_size(px(11.5))
                    .text_color(palette.faint)
                    .child(row.group),
            );
            group = Some(row.group);
        }
        list = match row.kind {
            RowKind::Placeholder => list.child(placeholder(palette)),
            RowKind::Note => list.child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .text_color(palette.muted)
                    .child(row.name.clone()),
            ),
            RowKind::Pick if row.arrived => {
                let key = SharedString::from(format!("{id}-arrived-{}", row.name));
                list.child(nexus_desktop_ui::motion::arrive(
                    pick_row(id, ix, ix == active, row, palette, pick.clone(), cx),
                    key,
                    4.,
                ))
            }
            RowKind::Pick => list.child(pick_row(id, ix, ix == active, row, palette, pick.clone(), cx)),
        };
    }
    let menu = v_flex()
        .id(id)
        .occlude()
        .w(px(look.width))
        .rounded(px(12.))
        .floating_ground(12., palette.menu, false, &palette)
        .shadow(palette.pop_shadow(palette.border))
        .text_size(px(13.))
        .child(list)
        .when_some(foot, |menu, foot| menu.child(foot_line(id, foot, palette)))
        .when(!look.footer.is_empty(), |menu| menu.child(footer(look.footer, palette)));
    let layer = deferred(
        anchored()
            .anchor(if below { Anchor::TopLeft } else { Anchor::BottomLeft })
            .offset(point(px(0.), px(if below { 8. } else { -8. })))
            .snap_to_window_with_margin(px(12.))
            .child(phase.menu(id, if below { -4. } else { 4. }, menu)),
    )
    .with_priority(2);
    let corner = div().absolute().left_0();
    if below { corner.bottom_0() } else { corner.top_0() }
        .child(layer)
        .into_any_element()
}

/// What a click on row `ix` does, shared by every row of one menu.
type PickFn<T> = Rc<dyn Fn(&mut T, usize, &mut Window, &mut Context<T>)>;

fn pick_row<T: 'static>(
    id: &'static str,
    ix: usize,
    on: bool,
    row: MenuRow,
    palette: Palette,
    pick: PickFn<T>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let name = name(&row, palette);
    h_flex()
        .id((id, ix))
        .h(px(30.))
        .flex_none()
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .text_color(if on { palette.foreground } else { palette.muted })
        .when(on, |row| row.bg(palette.menu_hover))
        .when(row.dim, |row| row.opacity(0.6))
        .cursor_pointer()
        .hover(|style| menu_item_hover(style, palette))
        // On press, not click: the composer keeps the focus (the Nexus app's mousedown).
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                pick(this, ix, window, cx);
            }),
        )
        .children(glyph(row.icon, on, palette))
        // The name first: it keeps up to 70% of the row, and the hint takes what is left, on the right. A row
        // without a hint gives the name all of it.
        .child(
            div()
                .flex_none()
                .max_w(relative(if row.hint.is_empty() && row.end.is_empty() {
                    1.
                } else {
                    0.7
                }))
                .truncate()
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_right()
                .truncate()
                .font_family("Geist Mono")
                .text_size(px(11.))
                .text_color(palette.faint)
                .child(row.hint),
        )
        .when(!row.end.is_empty(), |line| {
            line.child(
                div()
                    .flex_none()
                    .font_family("Geist Mono")
                    .text_size(px(11.))
                    .text_color(palette.faint)
                    .child(row.end),
            )
        })
        .when(row.opens, |line| {
            line.child(Icon::new(Lucide::ChevronRight).size(px(12.)).text_color(palette.faint))
        })
}
