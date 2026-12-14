//! The find bar's drawing and its small rules: the field, the Aa / ab / .* toggles, "3 of 12", Previous, Next and
//! Close over the top right of a transcript, and the match colours. The chat, a Code session and the Changes tool each
//! own their search and hand a [`Bar`] here to draw.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::buttons::glyph;
use crate::glass::FloatingGround;
use crate::palette::Palette;

/// The match after `at` (`delta` 1) or before it (-1), going round at the ends.
pub fn step(at: usize, count: usize, delta: isize) -> usize {
    if count == 0 {
        0
    } else {
        (at as isize + delta).rem_euclid(count as isize) as usize
    }
}

const MATCH: Hsla = Hsla {
    h: 0.13,
    s: 0.95,
    l: 0.55,
    a: 0.32,
};
const CURRENT: Hsla = Hsla {
    h: 0.08,
    s: 0.95,
    l: 0.55,
    a: 0.7,
};

/// The colour of a match, and of the one stepped to.
pub fn mark_colors() -> (Hsla, Hsla) {
    (MATCH, CURRENT)
}

/// The find bar's toggles. The default (all off) is the chat's rule: any case, any part of a word, the text as typed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FindOptions {
    /// Match case (Aa).
    pub case: bool,
    /// Whole word (ab): the match's neighbours are not letters, digits or `_`.
    pub word: bool,
    /// Regular expression (.*).
    pub regex: bool,
}

/// What a find bar shows and does: the chat's (above), a Code session's (`code_find.rs`) and the Changes tool's
/// (`side/changes.rs`). `V` is the view that owns it.
pub struct Bar<V: 'static> {
    pub input: Option<Entity<InputState>>,
    /// "3 of 12", "No matches", or nothing.
    pub label: String,
    /// The label says there is no match: it shows in the danger colour.
    pub none: bool,
    /// No match to step to: the arrows are off.
    pub empty: bool,
    pub step: fn(&mut V, isize, &mut Context<V>),
    pub close: fn(&mut V, &mut Window, &mut Context<V>),
    /// A row under the field.
    pub footer: Option<AnyElement>,
    /// The match case, whole word and regex toggles, and the error line under the field. None: the bar has neither.
    pub options: Option<BarOptions<V>>,
}

/// A find bar's toggles (Aa, ab, .*) and what its pattern's error says.
pub struct BarOptions<V: 'static> {
    pub options: FindOptions,
    pub toggle: fn(&mut V, Toggle, &mut Context<V>),
    /// Why the pattern does not parse ("unclosed group"); the last good matches stay meanwhile.
    pub error: Option<String>,
}

/// One of the find bar's toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Case,
    Word,
    Regex,
}

impl Toggle {
    /// The toggle's tooltip, with its key: Alt+C, or ⌥C on macOS (as `⌘F` for find).
    pub fn tip(self, mac: bool) -> &'static str {
        match (self, mac) {
            (Toggle::Case, false) => "Match case (Alt+C)",
            (Toggle::Case, true) => "Match case (⌥C)",
            (Toggle::Word, false) => "Whole word (Alt+W)",
            (Toggle::Word, true) => "Whole word (⌥W)",
            (Toggle::Regex, false) => "Regular expression (Alt+R)",
            (Toggle::Regex, true) => "Regular expression (⌥R)",
        }
    }
}

impl FindOptions {
    /// These options with `toggle` flipped.
    pub fn toggled(mut self, toggle: Toggle) -> Self {
        match toggle {
            Toggle::Case => self.case = !self.case,
            Toggle::Word => self.word = !self.word,
            Toggle::Regex => self.regex = !self.regex,
        }
        self
    }
}

/// How wide a find bar is: wider with its toggles.
pub fn bar_width(options: bool) -> f32 {
    if options { 440. } else { 380. }
}

/// A find bar over the top right of a transcript: the field, the toggles when it has them, the count, Previous, Next
/// and Close.
pub fn find_bar<V: 'static>(bar: Bar<V>, palette: Palette, cx: &mut Context<V>) -> impl IntoElement {
    let Bar {
        input,
        label,
        none,
        empty,
        step,
        close,
        footer,
        options,
    } = bar;
    let width = bar_width(options.is_some());
    let (toggles, error) = match options {
        Some(BarOptions { options, toggle, error }) => {
            let chip = |id: &'static str, text: &'static str, on: bool, which: Toggle| {
                let tip = which.tip(cfg!(target_os = "macos"));
                div()
                    .id(id)
                    .h(px(24.))
                    .min_w(px(26.))
                    .px(px(4.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .font_family("Geist Mono")
                    .text_size(px(12.))
                    .text_color(if on { palette.foreground } else { palette.faint })
                    .when(on, |chip| chip.bg(palette.selected))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| toggle(this, which, cx)))
                    .child(text)
            };
            let row = h_flex()
                .flex_none()
                .gap(px(2.))
                .child(chip("find-case", "Aa", options.case, Toggle::Case))
                .child(chip("find-word", "ab", options.word, Toggle::Word))
                .child(chip("find-regex", ".*", options.regex, Toggle::Regex));
            (Some(row), error)
        }
        None => (None, None),
    };
    let button = |id: &'static str, icon: Lucide, tip: &'static str, enabled: bool| {
        div()
            .id(id)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .active(|style| style.opacity(0.8))
            })
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .child(glyph(icon, if enabled { palette.icon } else { palette.faint }).size(px(16.)))
    };
    let row = h_flex()
        .h(px(40.))
        .pl(px(12.))
        .pr(px(6.))
        .gap(px(6.))
        .items_center()
        .child(glyph(Lucide::Search, palette.muted))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(14.))
                .children(input.map(|input| Input::new(&input).appearance(false))),
        )
        .children(toggles)
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .font_family("Geist Mono")
                .text_color(if none { palette.destructive } else { palette.faint })
                .child(label),
        )
        .child(
            button("find-prev", Lucide::ChevronUp, "Previous match (Shift+Enter)", !empty)
                .on_click(cx.listener(move |this, _, _, cx| step(this, -1, cx))),
        )
        .child(
            button("find-next", Lucide::ChevronDown, "Next match (Enter)", !empty)
                .on_click(cx.listener(move |this, _, _, cx| step(this, 1, cx))),
        )
        .child(
            button("find-close", Lucide::X, "Close (Esc)", true)
                .on_click(cx.listener(move |this, _, window, cx| close(this, window, cx))),
        );
    motion_bar(
        v_flex()
            .id("find-bar")
            .absolute()
            .top(px(12.))
            .right(px(24.))
            .w(px(width))
            .rounded(px(12.))
            .floating_ground(12.0, palette.pop, false, &palette)
            .shadow_md()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    close(this, window, cx);
                }
            }))
            .child(row)
            .when_some(error, |bar, error| {
                bar.child(
                    div()
                        .px(px(12.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .text_color(palette.destructive)
                        .child(format!("Invalid pattern: {error}")),
                )
            })
            .children(footer),
    )
}

fn motion_bar(bar: Stateful<Div>) -> impl IntoElement {
    crate::motion::fade_in(bar, "find-bar-in")
}

/// Scroll the chat so `bounds` (window coordinates) shows, a third of the way down when it was off screen.
pub fn reveal_bounds(list: &ListState, bounds: gpui_kit::Bounds<Pixels>) {
    let view = list.viewport_bounds();
    let margin = px(56.);
    if bounds.top() >= view.top() + margin && bounds.bottom() <= view.bottom() - margin {
        return;
    }
    let want = view.top() + view.size.height / 3.;
    list.scroll_by(bounds.top() - want);
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn a_toggle_flips_its_option_alone_and_the_bar_widens_with_them() {
        use super::{FindOptions, Toggle, bar_width};
        let none = FindOptions::default();
        assert!(none.toggled(Toggle::Case).case);
        assert_eq!(none.toggled(Toggle::Word).toggled(Toggle::Word), none);
        let regex = none.toggled(Toggle::Regex);
        assert!(regex.regex && !regex.case && !regex.word);
        assert_eq!(bar_width(true), 440.);
        assert_eq!(bar_width(false), 380.);
        assert_eq!(Toggle::Case.tip(false), "Match case (Alt+C)");
        assert_eq!(Toggle::Regex.tip(true), "Regular expression (⌥R)");
    }

    #[test]
    fn steps_round_at_the_ends() {
        assert_eq!(step(0, 3, 1), 1);
        assert_eq!(step(2, 3, 1), 0);
        assert_eq!(step(0, 3, -1), 2);
        assert_eq!(step(0, 0, 1), 0);
    }
}
