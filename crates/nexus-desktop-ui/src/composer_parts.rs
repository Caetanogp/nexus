//! The composer's drawing pieces: its box, ring, shadow and tray, the one-line and classic layouts, and the attach, send,
//! queue and stop buttons. The app's composer (`workspace/composer.rs`) builds the box from them. They hold no state.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::palette::Palette;
use crate::tooltip::Tip as _;

/// The composer's corners (`--radius-composer`).
pub const RADIUS: f32 = crate::tokens::radius::COMPOSER;

/// How far the composer's ring and near shadow reach outside its box, the room a scroll box leaves them.
pub const HALO_WIDTH: f32 = 4.;

/// A scroll box that holds a composer as wide as itself: room for what lies outside the composer's box.
///
/// A scroll box clips what it holds to its own bounds. Around a composer as wide as itself, it cut what lies outside the
/// box down to the corners. The box takes that reach as padding and gives it back as a negative margin, so
/// its clip holds it and the composer keeps its place. Leave the box's width to its parent's stretch: a full width
/// would ignore the margins and narrow the composer.
///
/// The room holds the ring, not the whole soft shadow (`composer_shadow` reaches about 50px), so use a scroll box only
/// while the composer must scroll: the clip still cuts the shadow's far part into a square.
pub fn halo_room(scroll: Stateful<Div>) -> Stateful<Div> {
    scroll.p(px(HALO_WIDTH)).m(px(-HALO_WIDTH))
}

/// The composer's fill: the board's Composer surface, white or
/// #323236, at the window's transparency (`frost::Look::surface`): 94% on Frost, see-through on Glass, solid on Opaque.
pub fn composer_fill(palette: Palette) -> Hsla {
    crate::frost::Look::now(&palette).surface
}

/// The composer's soft shadow, the board's: a 1px drop and a 6px one.
pub fn composer_shadow(palette: Palette) -> Vec<BoxShadow> {
    let (near, far) = if palette.dark { (0.15, 0.18) } else { (0.05, 0.06) };
    let drop = |alpha: f32, y: f32, blur: f32| BoxShadow {
        color: black().opacity(alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![drop(near, 1., 2.), drop(far, 6., 16.)]
}

/// The composer's ring: the board's hairline at rest; focused, or with files dragged over the window, a neutral ink a
/// few steps stronger. No hue and no glow: the toolbar's pill and Stop's arc say what the session does.
pub fn composer_ring(focused: bool, palette: Palette) -> Hsla {
    let alpha = if focused { 0.2 } else { 0.06 };
    if palette.dark {
        white().opacity(alpha)
    } else {
        black().opacity(alpha)
    }
}

/// The composer's frame: the box (`composer_shell`), with its ring.
pub fn composer_frame(box_: Div, focused: bool, palette: Palette) -> Div {
    div()
        .relative()
        .w_full()
        .child(box_.border_color(composer_ring(focused, palette)))
}

/// The top corners of the tray over the box.
const TRAY_RADIUS: f32 = 12.;

/// The tray over the composer's box: messages already sent that wait for the turn (a chat's queue, a Code session's
/// "On queue"). The message being written stays in the box, with its stacked replies. It sits 12px in from the box's sides on
/// the box's own surface, a shade darker, and its foot meets the box's top edge. It draws no ring of its own: a second
/// outline over the box's ring and shadow read as a stray border, so the shade alone sets it apart.
pub fn composer_tray(frosted: bool, palette: Palette) -> Div {
    let fill = composer_fill(palette);
    let surface = if frosted {
        crate::art_glass::frost(TRAY_RADIUS, fill, None).into_any_element()
    } else {
        crate::glass::glass(TRAY_RADIUS, fill, None).into_any_element()
    };
    // The surface runs on under the tray's foot and is cut there, so its foot has square corners.
    let ground = div()
        .absolute()
        .inset_0()
        .rounded_t(px(TRAY_RADIUS))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(-TRAY_RADIUS))
                .child(surface),
        )
        // The shade rounds its own top corners: GPUI clips children to a rectangle and ignores the ground's radii.
        .child(div().absolute().inset_0().rounded_t(px(TRAY_RADIUS)).bg(palette.hover));
    v_flex()
        .relative()
        .mx(px(12.))
        .pb(px(6.))
        .rounded_t(px(TRAY_RADIUS))
        .child(ground)
}

/// Shared shell geometry, with the board's plain surface: its fill and its soft shadow. The surface is anchored
/// independently of content padding. On a new session's art (`frosted`) the fill lies on the art's frost
/// (`backdrop::frost`); elsewhere on a blur of what is under it (`glass.rs`).
pub fn composer_shell(frosted: bool, palette: Palette) -> Div {
    let fill = composer_fill(palette);
    let surface = composer_surface().debug_selector(|| "composer-surface".into());
    let surface = if frosted {
        surface.child(crate::art_glass::frost(RADIUS, fill, None))
    } else {
        surface.child(crate::glass::glass(RADIUS, fill, None))
    };
    v_flex()
        .relative()
        .min_w_0()
        .w_full()
        .rounded(px(RADIUS))
        .border_1()
        .shadow(composer_shadow(palette))
        .child(surface)
}

/// Where the composer's glass or frost lies: over the shell's whole box, border included, with the shell's corners.
/// An absolute child is laid out in its parent's padding box, 1px inside the border, so `inset_0` would leave the
/// surface's 16px corners rounder than the border's 15px inner curve: at each corner a sliver of what lies under the
/// box (the art) showed between the two. The surface draws no ring of its own: the shell's border
/// (`composer_frame`) is the one ring, and GPUI paints it after the children, over the surface's edge.
pub fn composer_surface() -> Div {
    div().absolute().inset(px(-1.))
}

/// How far the line's buttons sit over its foot: the text area keeps 8px under its last line, so a 28px button 5px up
/// shares that line's middle.
pub const LINE_TOOL_LIFT: f32 = 5.;

/// The height of every round button on the composer's line and toolbar (attach, mic, voice, stop, send): one height,
/// so their middles share the text's last line.
pub const TOOL_SIZE: f32 = 28.;

/// The composer's one line: attach, the text, then the buttons that act on it. The text grows upward; the buttons
/// stay on its last line.
pub fn composer_line() -> Div {
    h_flex()
        .debug_selector(|| "composer-line".into())
        .w_full()
        .items_end()
        .gap(px(4.))
        .py(px(3.))
        .px(px(8.))
}

/// The line's text: one line tall at rest (the text area's own 8px above and under a 21.75px line).
pub fn composer_line_input(textarea: Textarea) -> Div {
    div()
        .debug_selector(|| "composer-input".into())
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        // The text gives way to the buttons in a narrow box: its own width never pushes them out.
        .overflow_hidden()
        .text_size(px(14.5))
        .line_height(relative(1.5))
        // The entire visible writing area must receive the textarea's mouse events.
        .child(textarea.flex_grow_1())
}

/// The line's buttons, beside the text's last line.
pub fn composer_line_tools() -> Div {
    h_flex().flex_none().gap(px(4.)).pb(px(LINE_TOOL_LIFT))
}

/// The tallest the line's text is while it holds one line: the text area's 8px above and under a 21.75px line, with
/// room for rounding. Taller, the text has wrapped.
pub const ONE_LINE_TEXT: f32 = 44.;

/// Whether the one-line composer stacks: the text across the whole box, its buttons on a row under it. It stacks once
/// the text wraps past one line (`text_height` over [`ONE_LINE_TEXT`]), and stays stacked until the text is empty: the
/// stacked text is wider, so it may fit one line again, and the box must not flip back and forth as the person types.
pub fn line_stacks(stacked: bool, empty: bool, text_height: f32) -> bool {
    !empty && (stacked || text_height > ONE_LINE_TEXT)
}

/// The stacked composer (`line_stacks`): the text across the whole box, then [`composer_stack_row`].
pub fn composer_stack() -> Div {
    v_flex()
        .debug_selector(|| "composer-stacked".into())
        .w_full()
        .pt(px(3.))
        .pb(px(8.))
        .px(px(8.))
}

/// The stacked composer's text, the whole box wide, as tall as its lines.
pub fn composer_stack_input(textarea: Textarea) -> Div {
    div()
        .debug_selector(|| "composer-input".into())
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .text_size(px(14.5))
        .line_height(relative(1.5))
        // The entire visible writing area must receive the textarea's mouse events.
        .child(textarea.flex_grow_1())
}

/// The stacked composer's row under its text: attach on the left, the line's buttons on the right.
pub fn composer_stack_row() -> Div {
    h_flex()
        .debug_selector(|| "composer-stacked-row".into())
        .w_full()
        .items_center()
        .gap(px(4.))
}

/// The classic composer's text (Settings › Appearance › Minimal composer off): 16px in and 14px down, as the Nexus
/// app's, and 62px tall at least, so the toolbar under it sits where the Nexus app's does.
pub fn classic_input(textarea: Textarea) -> Div {
    div()
        .debug_selector(|| "composer-input".into())
        .flex()
        .flex_col()
        .min_h(px(62.))
        .px(px(6.))
        .pt(px(6.))
        .text_size(px(14.5))
        .line_height(relative(1.5))
        // The entire visible writing area must receive the textarea's mouse events.
        .child(textarea.flex_grow_1())
}

/// The classic composer's toolbar under its text: attach and the chips on the left, dictation and send on the right.
pub fn classic_toolbar() -> Div {
    h_flex()
        .debug_selector(|| "composer-toolbar".into())
        .min_h(px(28.))
        .pt(px(14.))
        .pr(px(12.))
        .pb(px(10.))
        .pl(px(16.))
        .gap(px(8.))
}

/// What a composer lays out around its text, outside the session page.
pub struct ComposerBody {
    pub textarea: Textarea,
    /// The text is empty: a stacked box goes back to one line.
    pub empty: bool,
    /// Whether the one-line box has stacked ([`line_stacks`]). The composer keeps it from frame to frame.
    pub stacked: Rc<Cell<bool>>,
    pub attach: Option<AnyElement>,
    /// The classic toolbar's chips, after attach. A minimal composer has them in the strip under its box.
    pub chips: Option<AnyElement>,
    /// The buttons that act on the text, left to right, each with its own gap or slot.
    pub tools: Vec<AnyElement>,
}

/// The rows of a composer's box that hold its text: one line with attach, the text and the tools (`minimal`), or the
/// text over a toolbar (Settings › Appearance › Minimal composer off). The one line stacks once its text wraps, as the
/// session's ([`line_stacks`]).
pub fn composer_body(minimal: bool, body: ComposerBody) -> Vec<AnyElement> {
    if minimal {
        let stacked = line_stacks(body.stacked.get(), body.empty, 0.);
        body.stacked.set(stacked);
        let attach = body.attach.map(|attach| {
            div()
                .flex_none()
                .when(!stacked, |slot| slot.pb(px(LINE_TOOL_LIFT)))
                .child(attach)
        });
        let tools = composer_line_tools().children(body.tools);
        if stacked {
            let row = composer_stack_row()
                .children(attach)
                .child(div().flex_1())
                .child(tools.pb_0());
            let stack = composer_stack().child(composer_stack_input(body.textarea)).child(row);
            return vec![stack.into_any_element()];
        }
        // The text's height says when it wraps: the box stacks from the next frame.
        let (empty, stacks) = (body.empty, body.stacked);
        let measure = canvas(
            move |bounds, window, cx| {
                if line_stacks(false, empty, f32::from(bounds.size.height)) {
                    stacks.set(true);
                    window.defer(cx, |window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let line = composer_line()
            .children(attach)
            .child(composer_line_input(body.textarea).relative().child(measure))
            .child(tools);
        return vec![line.into_any_element()];
    }
    vec![
        classic_input(body.textarea).into_any_element(),
        classic_toolbar()
            .w_full()
            .gap(px(3.))
            .children(body.attach)
            .children(body.chips)
            .child(div().flex_1())
            .children(body.tools)
            .into_any_element(),
    ]
}

/// Attach (`.composer-attach`): a 28px ring with a plus; filled while its menu is open.
pub fn attach_ring(id: impl Into<ElementId>, open: bool, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(TOOL_SIZE))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(palette.control_ring(open))
        .text_color(if open { palette.foreground } else { palette.icon })
        .when(open, |button| button.bg(palette.control_fill(true)))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(palette.control_fill(false))
                .border_color(palette.control_ring(true))
                .text_color(palette.foreground)
        })
        .active(|style| style.bg(palette.control_fill(true)))
        .child(
            div()
                .debug_selector(|| "composer-attach-icon".into())
                .child(Icon::new(Lucide::Plus).size(px(16.))),
        )
}

/// Send (`.composer-send`): a 28px filled circle with an arrow, faded while there is nothing to send.
pub fn send_circle(id: impl Into<ElementId>, enabled: bool, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(TOOL_SIZE))
        .ml(px(4.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(palette.primary)
        .when(!enabled, |button| button.opacity(0.4))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.opacity(0.88))
                .active(|style| style.opacity(0.72))
        })
        .child(
            Icon::new(Lucide::ArrowUp)
                .size(px(16.))
                .text_color(palette.primary_foreground),
        )
}

/// A hairline 28px pill beside Send while a turn runs, with its glyph and label.
pub fn queue_pill(id: impl Into<ElementId>, icon: Lucide, label: SharedString, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(TOOL_SIZE))
        .ml(px(4.))
        .pl(px(10.))
        .pr(px(12.))
        .gap(px(6.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|style| style.bg(palette.raised))
        .active(|style| style.opacity(0.72))
        .child(Icon::new(icon).size(px(14.)))
        .child(label)
}

/// Stop: a 28px ring with a square, and an arc in `tone` turning on it while the work goes on (still when `still`).
/// With `marks`, a turning arc is left to the chat dock's marks view (`composer_marks.rs`), and only its place drawn.
pub fn stop_ring(
    id: &'static str,
    tone: Hsla,
    still: bool,
    marks: Option<&Rc<crate::composer_marks::Marks>>,
    palette: Palette,
) -> Stateful<Div> {
    // The ring's own box (the border is drawn inside it), so the arc lies on the hairline, not beside it.
    let arc = svg()
        .path(crate::assets::STOP_ARC)
        .absolute()
        .top(px(-1.))
        .left(px(-1.))
        .size(px(28.))
        .text_color(tone);
    let arc = if still {
        arc.into_any_element()
    } else if let Some(marks) = marks {
        let place = div().absolute().top(px(-1.)).left(px(-1.)).size(px(28.));
        marks
            .place(crate::composer_marks::Mark::Arc, tone, place)
            .into_any_element()
    } else {
        arc.with_animation(
            "stop-arc",
            Animation::new(crate::composer_marks::ARC_TURN)
                .repeat()
                .with_max_fps(crate::motion::LOOP_FPS),
            |arc, delta| arc.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
    };
    div()
        .id(id)
        .group(id)
        .relative()
        .size(px(28.))
        .ml(px(4.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(palette.control_ring(false))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(palette.control_fill(false))
                .border_color(palette.control_ring(true))
        })
        .active(|style| style.bg(palette.control_fill(true)))
        .child(arc)
        .child(
            div()
                .size(px(9.))
                .rounded(px(2.))
                .bg(palette.foreground)
                .opacity(0.85)
                .group_hover(id, |style| style.opacity(1.)),
        )
}

/// The note over the composer's box (a failed send, a budget, a bad attachment), with the link that may end it
/// (dictation's). It sits outside the box's ring, at the transcript's foot, as a chat app shows a send error: the box
/// holds only what the person writes. It is as wide as the box, and its text starts where the box's text starts.
/// A person can select and copy the note, to paste into a report or a search.
pub fn composer_note_line(note: SharedString, link: Option<impl IntoElement>, palette: Palette) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(px(6.))
        .pb(px(8.))
        .px(px(16.))
        .text_size(px(13.5))
        .text_color(palette.muted)
        // It wraps at the composer's edge: text alone in a row keeps its whole length.
        .child(
            div()
                .min_w(px(0.))
                .max_w_full()
                .debug_selector(|| "composer-note-text".into())
                .child(crate::message_text::MessageText::new("composer-note", note)),
        )
        .children(link)
}

/// `.composer-drop`: what a drop does, over a composer's box while files are dragged over the window, and what it
/// takes ([`drop_hint`]). It fades in (`motion::fade_in`). The session's and the side chat's composers draw the same one.
pub fn drop_overlay(label: impl Into<SharedString>, hint: SharedString, palette: Palette) -> impl IntoElement {
    let overlay = v_flex()
        .absolute()
        .inset_0()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(palette.foreground)
        .bg(palette.raised.opacity(0.92))
        .items_center()
        .justify_center()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(13.5))
                .text_color(palette.foreground)
                .child(label.into()),
        )
        .child(div().text_size(px(12.)).text_color(palette.muted).child(hint));
    crate::motion::fade_in(overlay, "composer-drop")
}

/// A button that comes and goes in a composer's toolbar (Stop, Queue, Send): it opens and closes in width
/// (`motion::reveal_width`), so Stop slides in where Send slides out. While it leaves it takes no clicks.
pub fn toolbar_slot(id: &'static str, shown: bool, button: impl IntoElement) -> impl IntoElement {
    let button = if shown {
        button.into_any_element()
    } else {
        div()
            .relative()
            .child(button)
            .child(div().id("leaving").absolute().inset_0().occlude())
            .into_any_element()
    };
    crate::motion::reveal_width(id, shown, Some(button))
}

/// The activity pill's dot in `tone`. It breathes as the brand's calm working mark (`motion::BREATHE`), not a blink,
/// and holds still when `still` (less motion, or a wait, where nothing works).
pub fn activity_dot(tone: Hsla, still: bool) -> AnyElement {
    let dot = div().size(px(6.)).flex_none().rounded_full().bg(tone);
    if still {
        return dot.into_any_element();
    }
    dot.with_animation(
        "composer-activity-dot",
        Animation::new(crate::motion::BREATHE)
            .repeat()
            .with_max_fps(crate::motion::LOOP_FPS)
            .with_easing(pulsating_between(0.62, 1.0)),
        |dot, delta| dot.opacity(delta),
    )
    .into_any_element()
}

/// The activity pill at the strip's left end: quiet text as the toolbar's chips, no fill. The dot, the words, and the
/// clock since `since` in tabular figures, so it does not jitter as it counts. A `narrow` composer keeps the dot and
/// the clock; the words move to the tooltip.
pub fn activity_pill(
    id: impl Into<ElementId>,
    dot: AnyElement,
    label: SharedString,
    since: Option<std::time::Instant>,
    narrow: bool,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .when(narrow, |pill| pill.tip_status(label.clone()))
        .h(px(28.))
        .px(px(6.))
        .gap(px(7.))
        .flex_none()
        .text_size(px(13.))
        .text_color(palette.muted)
        .child(dot)
        .when(!narrow, |pill| pill.child(label))
        .when_some(since, |pill, since| {
            pill.child(
                div()
                    .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
                    .text_color(palette.faint)
                    .child(crate::format::elapsed_clock(since.elapsed())),
            )
        })
}

/// Cmd+Enter: the keys that send a Code session's message into its running turn (and a chat's next message now).
pub fn queue_keys() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘↩"
    } else {
        "Ctrl+Enter"
    }
}

#[cfg(test)]
mod tests {
    use super::{ONE_LINE_TEXT, line_stacks};

    #[test]
    fn one_line_of_text_keeps_the_line() {
        assert!(!line_stacks(false, false, 38.));
    }

    #[test]
    fn wrapped_text_stacks() {
        assert!(line_stacks(false, false, 60.));
    }

    #[test]
    fn stacked_text_stays_stacked_when_it_fits_one_line_again() {
        assert!(line_stacks(true, false, ONE_LINE_TEXT - 6.));
    }

    #[test]
    fn empty_text_goes_back_to_one_line() {
        assert!(!line_stacks(true, true, 38.));
        assert!(!line_stacks(true, true, 60.));
    }
}
