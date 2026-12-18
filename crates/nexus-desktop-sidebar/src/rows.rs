//! The sidebar's rows, as the app draws them: their sizes, a place's row, a session's row with its state mark and name
//! tag, a group's head, the words for a session's state, hints and small buttons. Moved from the app's
//! `workspace/sidebar.rs`, which re-exports them at their old names.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_composer::status_marks::{MARK, status_mark};
use nexus_desktop_sessions::code::Status;
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::menu::menu_item_hover;
use nexus_desktop_ui::motion::HoverFade as _;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip::Tip as _;
use nexus_desktop_ui::{motion, tokens};

/// A picked row's fill: the primary tone, soft enough to keep the text readable, stronger than the open row's grey.
/// Moved from the app's `workspace/sidebar_select.rs`.
pub fn picked_fill(palette: Palette) -> Hsla {
    palette.primary.opacity(if palette.dark { 0.22 } else { 0.16 })
}

/// Rows: 32px high, 13.5px text (`.nav-link`, `.wb-thread`).
pub const ROW: f32 = 32.;
pub const ROW_TEXT: f32 = 13.5;
/// Where a project's session titles start, inside the row: under the project's name. Rows have no icon before
/// the title, so the title takes the place the state mark had.
pub const SESSION_INDENT: f32 = 32.;
/// A linked session's row, inside its parent's line (`session_tree::nest`, 18px in): its title 16px past its parent's.
pub const CHILD_INDENT: f32 = 30.;

/// A place: an icon and a name, 32px high, filled when it is where the person is.
pub fn place_row(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    place_row_with(id, glyph(icon, palette.icon).size(px(16.)), label, selected, palette)
}

/// A place row with any 16px icon: the Assistant's is the Nexus mark, not a Lucide icon.
pub fn place_row_with(
    id: &'static str,
    icon: impl IntoElement,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .debug_selector(|| id.into())
        .h(px(ROW))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(tokens::radius::CONTROL))
        .text_size(px(ROW_TEXT))
        .cursor_pointer()
        .relative()
        .when(selected, |row| row.bg(palette.selected).text_color(palette.foreground))
        // The fill fades under the pointer; a selected row is filled already.
        .when(!selected, |row| {
            row.child(motion::hover_fill("hover", palette.hover, 8.))
        })
        // Hover is set on every row, selected or not: left off a selected row, it kept the last hover's bright text
        // once the row lost its selection.
        .hover(move |style| style.text_color(palette.foreground))
        .when(!selected, |row| row.text_color(palette.secondary))
        .active(|style| style.opacity(0.85))
        .child(icon)
        .child(div().flex_1().child(label))
}

/// A session row: a leading state mark (the Agents tab's side chats), its title and how long ago it moved. The sidebar's
/// rows pass no mark and no age: canon rows start with the title and end with the state ([`state_slot`]), which the
/// caller adds after the row's text. With `title_tooltip`, hovering
/// a cut title shows the whole of it; a Code session's row shows its card instead (`session_peek.rs`). `retitled`:
/// when the title last changed on screen, so the new one rises into place (`motion::retitle`).
#[allow(clippy::too_many_arguments)]
pub fn thread_row(
    id: SharedString,
    title: SharedString,
    name: Option<&str>,
    age: Option<String>,
    status: Option<(&str, Status)>,
    selected: bool,
    picked: bool,
    title_tooltip: bool,
    retitled: Option<std::time::Instant>,
    palette: Palette,
) -> Stateful<Div> {
    let mark = status.map(|(id, status)| status_mark(id, status, palette));
    thread_row_marked(
        id,
        title,
        name,
        age,
        mark,
        selected,
        picked,
        title_tooltip,
        retitled,
        palette,
    )
}

/// [`thread_row`] with its leading mark (if any) drawn by the caller.
#[allow(clippy::too_many_arguments)]
pub fn thread_row_marked(
    id: SharedString,
    title: SharedString,
    name: Option<&str>,
    age: Option<String>,
    mark: Option<AnyElement>,
    selected: bool,
    picked: bool,
    title_tooltip: bool,
    retitled: Option<std::time::Instant>,
    palette: Palette,
) -> Stateful<Div> {
    // A picked row (bulk selection) is filled in the primary tone, hovered or not.
    let fill = if picked {
        Some(picked_fill(palette))
    } else if selected {
        Some(palette.selected)
    } else {
        None
    };
    let selected = selected || picked;
    // Tests find the title by its row's id.
    let selector = format!("{id}-title");
    h_flex()
        .id(id.clone())
        .h(px(ROW))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(tokens::radius::CONTROL))
        .text_size(px(ROW_TEXT))
        .cursor_pointer()
        .relative()
        .when_some(fill, |row, fill| row.bg(fill).text_color(palette.foreground))
        // Hover, press, selection and picking fade in and out (`motion::HoverFade`). A filled row keeps its fill.
        .hover_fade()
        // Hover is set on every row, selected or not: left off a selected row, it kept the last hover's bright text
        // once the row lost its selection.
        .hover(move |style| {
            let style = style.text_color(palette.foreground);
            if fill.is_some() { style } else { style.bg(palette.hover) }
        })
        .when(!selected, |row| row.text_color(palette.secondary))
        .active(|style| style.opacity(0.85))
        .when_some(mark, |row, mark| {
            row.child(if picked { picked_mark(palette) } else { mark })
        })
        // The row's text: its title, and a named session's name. A person picks a session by its name, so the name
        // shows whole up to `ROW_NAME_SHARE` of the text and the title takes the rest. A long title fades out at its
        // right edge (`title_fade.rs`), the name's tag ends in an ellipsis, and with `title_tooltip` hovering the
        // title shows both whole (a Code row shows its card instead).
        .child({
            let tip = row_tip(&title, name);
            // The title says whether it fades, so its tooltip shows only then.
            let cut = std::rc::Rc::new(std::cell::Cell::new(false));
            let tag = format!("{id}-name");
            let shown = title.clone();
            h_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(8.))
                .child(motion::retitle(
                    div()
                        .id("title")
                        .debug_selector(move || selector)
                        .relative()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when(title_tooltip, |text| text.tip_cut(tip, cut.clone()))
                        .child(nexus_desktop_ui::title_fade::fading_title(title).report_cut(cut)),
                    &shown,
                    retitled,
                ))
                .when_some(name, |text, name| {
                    let selector = format!("{tag}={name}");
                    text.child(
                        session_name_tag(name, relative(ROW_NAME_SHARE).into(), palette)
                            .debug_selector(move || selector),
                    )
                })
        })
        .when_some(age, |row, age| row.child(hint(age, palette)))
}

/// A row's hover text: its whole title, and a named session's whole name, which its tag may cut.
pub fn row_tip(title: &SharedString, name: Option<&str>) -> SharedString {
    match name {
        Some(name) => format!("{title} · name: {name}").into(),
        None => title.clone(),
    }
}

/// A picked row's mark: a filled primary dot with a check, in the state mark's 16px box.
pub fn picked_mark(palette: Palette) -> AnyElement {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.primary)
                .child(glyph(Lucide::Check, palette.primary_foreground).size(px(10.))),
        )
        .into_any_element()
}

/// The mark a session row ends with, by its state: none at rest, so a mark always says something (work, a wait, an
/// unread reply, a failure, a wake-up); else its state. A grey dot at rest told the person nothing.
pub fn row_mark(status: Status) -> Option<Status> {
    match status {
        Status::Idle => None,
        status => Some(status),
    }
}

/// A row's state slot (canon `.nx-part-right`'s 16px box): its mark, or nothing in the same width, so titles end in
/// one column whatever the state. The box is fixed and centres its mark, so a 12px moon and a 16px working mark sit on
/// the same centre: the slot, not the glyph, sets the column.
pub fn state_slot(mark: Option<AnyElement>) -> Div {
    div()
        .size(px(MARK))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .children(mark)
}

/// A section's head, as Pinned's (canon `head()`): 32px high, 10px under what is above it, the row's text
/// size at medium weight.
pub fn group_head(title: impl Into<SharedString>, palette: Palette) -> Div {
    let title: SharedString = title.into();
    group_head_frame(palette).child(title)
}

/// The gap over a group head, between it and the list above.
pub const HEAD_GAP: f32 = 10.;

/// A group head with no title yet: a section's puts its name or name field in it, then its ⋯.
pub fn group_head_frame(palette: Palette) -> Div {
    h_flex()
        .h(px(ROW))
        .mt(px(HEAD_GAP))
        .pl(px(8.))
        .pr(px(4.))
        .text_size(px(ROW_TEXT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
}

/// The word for a session's state while it works or waits on the person: the hover card and the Agents tab's side
/// chats say it. None at rest or failed. The sidebar's rows show only the mark (canon: no state word, no age).
pub fn state_word(status: Status, palette: Palette) -> Option<AnyElement> {
    session_state_word(status, 0, palette)
}

/// [`state_word`] for a Code session whose agent waits on `waiting` things: "Waiting on 2 tasks". The hover
/// card says it; the session's row in the list says no word at all, only its mark.
pub fn session_state_word(status: Status, waiting: usize, palette: Palette) -> Option<AnyElement> {
    Some(
        div()
            .flex_none()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted)
            .child(state_text(status, waiting)?)
            .into_any_element(),
    )
}

/// The words of [`session_state_word`].
pub fn state_text(status: Status, waiting: usize) -> Option<SharedString> {
    Some(match status {
        Status::Running => tr("Working"),
        Status::NeedsYou => tr("Needs you"),
        Status::Background | Status::BackgroundUnread if waiting == 1 => tr("Waiting on 1 task"),
        Status::Background | Status::BackgroundUnread if waiting > 1 => tr("Waiting on {count} tasks")
            .replace("{count}", &waiting.to_string())
            .into(),
        Status::Background | Status::BackgroundUnread => tr("In background"),
        Status::Scheduled | Status::ScheduledUnread => tr("Scheduled"),
        Status::Failed | Status::Idle => return None,
    })
}

/// The strongest state among sessions, for a group that hides them (a folded project): needing the person outranks
/// working, working outranks work left in the background, and that outranks a wake-up. None when none of them works,
/// waits or is scheduled.
pub fn loudest(statuses: impl IntoIterator<Item = Status>) -> Option<Status> {
    let rank = |status: Status| match status {
        Status::NeedsYou => 4,
        Status::Running => 3,
        Status::Background | Status::BackgroundUnread => 2,
        Status::Scheduled | Status::ScheduledUnread => 1,
        Status::Failed | Status::Idle => 0,
    };
    statuses
        .into_iter()
        .filter(|status| rank(*status) > 0)
        .max_by_key(|status| rank(*status))
        // A folded group says only that something runs behind it, not that a reply waits in one of its sessions.
        .map(|status| match status {
            Status::BackgroundUnread => Status::Background,
            Status::ScheduledUnread => Status::Scheduled,
            status => status,
        })
}

/// A place's shortcut at its row's end (canon `.nx-navrow .end`): one run of mono text, 12px, faint, with no space
/// between the keys ("⌘J"; "Ctrl+J" off the Mac).
pub fn shortcut_hint(keys: &str, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .font_family("monospace")
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(compact_keys(keys))
}

/// A shortcut written key by key ("⌘ J", "Ctrl Shift J"), as one run: the Mac's symbols touch ("⌘J", "⇧⌘J"), and
/// named keys join with "+" ("Ctrl+J").
pub fn compact_keys(keys: &str) -> String {
    let named = keys
        .split(' ')
        .any(|key| key.chars().count() > 1 && key.chars().all(char::is_alphanumeric));
    keys.split(' ')
        .filter(|key| !key.is_empty())
        .collect::<Vec<_>>()
        .join(if named { "+" } else { "" })
}

/// Ages and shortcut hints: mono, 11px, faint.
pub fn hint(text: impl Into<SharedString>, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .font_family("monospace")
        .text_size(px(11.))
        .text_color(palette.faint)
        .child(text.into())
}

/// A sidebar row's name tag takes at most this share of the row's text (its title and its tag). A person picks a
/// session by its name, so the name comes first and the title takes what is left; past the share the name is cut too.
/// The row's hover text carries the whole title and name.
pub const ROW_NAME_SHARE: f32 = 0.6;
/// The top bar's name tag is at most this wide: a 40-character name is cut there.
pub const TITLE_NAME_MAX: f32 = 120.;

/// A named session's name (`nexus_workbench::session_name`), as the app's small tag (`ui::badge`), at most `max` wide
/// and cut with an ellipsis.
pub fn session_name_tag(name: &str, max: Length, palette: Palette) -> Div {
    nexus_desktop_ui::badge::badge(name.to_string(), palette)
        .max_w(max)
        .truncate()
}

pub fn count(count: usize, palette: Palette) -> impl IntoElement {
    div()
        .px(px(7.))
        .rounded_full()
        // The Frost board's count chip: ink at 7% under the primary text, a quiet pill rather than a black slab.
        .bg(if palette.dark {
            gpui_kit::white().opacity(0.07)
        } else {
            gpui_kit::black().opacity(0.07)
        })
        .font_family("monospace")
        .text_size(px(11.5))
        .text_color(palette.foreground)
        .child(if count >= 50 {
            "50+".to_string()
        } else {
            count.to_string()
        })
}

pub fn note(text: SharedString, color: Hsla) -> impl IntoElement {
    div().px(px(8.)).py(px(6.)).text_xs().text_color(color).child(text)
}

/// A 22px icon button for a row's own actions.
pub fn small_button(id: impl Into<ElementId>, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover_fade()
        .hover(|style| style.bg(palette.selected))
        .child(glyph(icon, palette.icon).size(px(14.)))
}

pub fn icon_button(id: &'static str, icon: Lucide, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(tokens::radius::CONTROL))
        .cursor_pointer()
        .hover_fade()
        .hover(|style| style.bg(palette.hover))
        .active(|style| style.opacity(0.8))
        .child(glyph(icon, palette.icon).size(px(16.)))
}

/// A sidebar menu row's height.
pub const MENU_ROW_HEIGHT: f32 = 30.;

pub fn menu_row(id: &'static str, icon: Lucide, label: impl Into<SharedString>, palette: Palette) -> Stateful<Div> {
    menu_row_still(id, icon, label, palette)
        .cursor_pointer()
        .hover_fade()
        .hover(|style| menu_item_hover(style, palette))
}

/// [`menu_row`] with no pointer and no hover, for a row that is drawn but unavailable.
pub fn menu_row_still(
    id: &'static str,
    icon: Lucide,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    menu_row_with_icon_color(id, icon, label, palette.icon)
}

pub fn menu_row_with_icon_color(
    id: &'static str,
    icon: Lucide,
    label: impl IntoElement,
    icon_color: Hsla,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(MENU_ROW_HEIGHT))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(tokens::radius::CONTROL))
        .child(glyph(icon, icon_color).size(px(16.)))
        .child(label)
}

/// Rows of grey bars, breathing, until the list arrives.
pub fn render_skeleton(palette: Palette, rows: usize) -> impl IntoElement {
    let widths = [0.7, 0.85, 0.6, 0.75, 0.5, 0.8];
    v_flex()
        .pt(px(8.))
        .gap(px(14.))
        .px(px(8.))
        .children(
            widths
                .into_iter()
                .take(rows)
                .map(|width| div().h(px(10.)).w(relative(width)).rounded(px(4.)).bg(palette.selected)),
        )
        .with_animation(
            "sessions-loading",
            Animation::new(motion::PULSE)
                .repeat()
                .with_max_fps(motion::LOOP_FPS)
                .with_easing(pulsating_between(0.4, 0.9)),
            |column, delta| column.opacity(delta),
        )
}

#[cfg(test)]
mod tests {
    use super::{compact_keys, loudest, row_mark, state_text};
    use nexus_desktop_sessions::code::Status;

    #[test]
    fn a_folded_project_shows_its_loudest_session() {
        use Status::*;
        assert_eq!(loudest([Idle, Running, Failed]), Some(Running));
        assert_eq!(loudest([Running, NeedsYou, Running]), Some(NeedsYou));
        assert_eq!(loudest([NeedsYou, Running]), Some(NeedsYou));
        assert_eq!(loudest([Idle, Failed]), None);
        assert_eq!(loudest([]), None);
        assert_eq!(loudest([Idle, BackgroundUnread]), Some(Background));
        assert_eq!(loudest([Background, Running]), Some(Running));
        assert_eq!(loudest([Background, NeedsYou]), Some(NeedsYou));
        // A wake-up is quieter than work that runs, and louder than rest.
        assert_eq!(loudest([Idle, ScheduledUnread]), Some(Scheduled));
        assert_eq!(loudest([Scheduled, Background]), Some(Background));
        assert_eq!(loudest([Failed, Scheduled]), Some(Scheduled));
    }

    #[test]
    fn a_session_at_rest_has_no_mark_and_every_other_state_keeps_its_own() {
        use Status::*;
        assert_eq!(row_mark(Idle), None);
        for status in [
            NeedsYou,
            Running,
            Failed,
            Background,
            BackgroundUnread,
            Scheduled,
            ScheduledUnread,
        ] {
            assert_eq!(row_mark(status), Some(status));
        }
    }

    #[test]
    fn shortcut_hints_have_no_space_between_keys() {
        assert_eq!(compact_keys("⌘ J"), "⌘J");
        assert_eq!(compact_keys("⌘ N"), "⌘N");
        assert_eq!(compact_keys("⌘ K"), "⌘K");
        assert_eq!(compact_keys("Ctrl K"), "Ctrl+K");
        assert_eq!(compact_keys("⇧ ⌘ J"), "⇧⌘J");
        assert_eq!(compact_keys("Ctrl J"), "Ctrl+J");
        assert_eq!(compact_keys("Ctrl Shift J"), "Ctrl+Shift+J");
    }

    #[test]
    fn the_hover_card_counts_what_the_agent_waits_on() {
        use Status::*;
        assert_eq!(state_text(Background, 2).as_deref(), Some("Waiting on 2 tasks"));
        assert_eq!(state_text(BackgroundUnread, 1).as_deref(), Some("Waiting on 1 task"));
        // An older host sends no list: no count.
        assert_eq!(state_text(Background, 0).as_deref(), Some("In background"));
        assert_eq!(state_text(Running, 3).as_deref(), Some("Working"));
        assert_eq!(state_text(Idle, 3), None);
    }
}
