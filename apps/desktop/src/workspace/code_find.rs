//! Find in a Code session (Ctrl+F, Cmd+F on macOS), as the Nexus app's (`find-bar.tsx`,
//! `find-logic.ts` and `find-marks.ts`): a bar over the transcript that finds text in the whole session, its older pages
//! too. It opens at the newest match. Enter and Shift+Enter (or the arrows) step through the matches, each scrolled to
//! and marked as the one shown; F3 and Mod+G (Shift for the previous) do too, and with find closed they open it again
//! with the last query. Esc closes it, leaves open what it opened for the match shown, so the match stays in view, and
//! gives the message box its focus back. Alt+C, Alt+W and Alt+R flip the bar's toggles (match case, whole word,
//! regular expression); a pattern that does not parse keeps the last good matches and says why under the field.
//!
//! It reads every part of the session (`find_parts`): your prompts, the agent's answers and thinking, each tool call's
//! summary and output, errors, and what each sub-agent was asked and did. A linked session's messages stay out. The
//! scope (`Scope`) narrows that to messages and answers, tools, or thinking, and the footer splits the count by kind
//! (`breakdown`). It counts in the stored text, so a block the list has not drawn is found too, and marks what is
//! drawn: an answer shows its Markdown rendered, so where it draws fewer matches than it holds, its last drawn one stands
//! in for the one shown. The matching is a compiled `Query` (`find_query.rs`). With its default options it is the
//! chat's (`find_bar.rs`'s `find_ranges`: any case, the text as typed), compared in NFC.
//!
//! A pass that would read more than `BACKGROUND_BYTES` of text not counted before counts on the background executor;
//! a result for an older query is dropped.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::RangeHighlight;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::code_dock::{MenuTrigger, menu_box, menu_row};
use super::code_view::CodeView;
use super::find_bar::{Bar, BarOptions, Toggle, find_bar, mark_colors, reveal_bounds, step};
use super::find_query::Query;
use super::{View, Workspace, glyph};
use crate::code::Block;
use crate::palette::Palette;

#[cfg(test)]
pub(super) use nexus_desktop_code_view::find::focused_parts;
pub(super) use nexus_desktop_code_view::find::{
    BACKGROUND_BYTES, CacheKey, FieldKey, Kept, Part, Scope, breakdown, count_label, field_key, focused_text,
    other_scopes, place_of,
};
pub(super) use nexus_desktop_code_view::find_count::{Counted, count_matches};

impl Workspace {
    pub(super) fn open_code_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.find.code.clone();
        let View::Code(view) = &mut self.view else { return };
        let find = &mut view.find;
        if find.input.is_none() {
            // This session's first find: the window's toggles and scope.
            find.options = kept.options;
            find.scope = kept.scope;
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder(format!("Find in the session ({})", key())));
            let subscription = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let query = state.read(cx).value().to_string();
                    this.code_find_typed(query, cx);
                }
                InputEvent::PressEnter { shift, .. } => this.code_find_step(if *shift { -1 } else { 1 }, cx),
                _ => {}
            });
            find.input = Some((input, subscription));
        }
        if !find.open {
            // Opened again: the newest match, as a new search.
            find.open = true;
            find.stamp = 0;
            find.shown = None;
        }
        if let Some((input, _)) = &find.input {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn close_code_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let find = &mut view.find;
        if !find.open {
            return;
        }
        for (text, _) in find.close().into_values() {
            if let Some(text) = text.upgrade() {
                text.update(cx, |state, cx| state.clear_range_highlights(cx));
            }
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Esc, the arrows and Alt+C, W and R in the find field, before the session sees them: Esc there closes find, not
    /// the agent's turn, and the Alt keys flip the toggles. True when it took the key.
    pub(super) fn code_find_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let View::Code(view) = &self.view else { return false };
        let Some((input, _)) = view.find.input.as_ref().filter(|_| view.find.open) else {
            return false;
        };
        if !input.focus_handle(cx).is_focused(window) {
            return false;
        }
        let Some(key) = field_key(keystroke) else {
            return false;
        };
        match key {
            FieldKey::Close => self.close_code_find(window, cx),
            FieldKey::Step(delta) => self.code_find_step(delta, cx),
            FieldKey::Toggle(toggle) => self.code_find_toggle(toggle, cx),
        }
        true
    }

    fn code_find_typed(&mut self, query: String, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        if query == view.find.query {
            return;
        }
        if !query.is_empty() {
            self.find.code.query = query.clone();
        }
        view.find.query = query;
        self.compile_code_find(cx);
    }

    /// Flip one of the bar's toggles, for this session and the window's next ones.
    fn code_find_toggle(&mut self, toggle: Toggle, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        view.find.options = view.find.options.toggled(toggle);
        self.find.code.options = view.find.options;
        self.compile_code_find(cx);
    }

    /// Compile the query with the toggles and find again. A pattern that does not parse keeps the last good matches,
    /// with its error under the field.
    fn compile_code_find(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let find = &mut view.find;
        match Query::new(&find.query, find.options) {
            Ok(compiled) => {
                find.compiled = compiled;
                find.error = None;
                find.version += 1;
                find.stamp = 0;
                find.shown = None;
                find.cache.clear();
                find.counting = None;
            }
            Err(error) => find.error = Some(error),
        }
        cx.notify();
    }

    /// Read only `scope`, for this session and the window's next ones.
    fn set_code_find_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let find = &mut view.find;
        find.scope_menu = false;
        if find.scope != scope {
            find.scope = scope;
            // Counted again for the scope, from the cache; the newest match in it shows.
            find.stamp = 0;
            find.shown = None;
            self.find.code.scope = scope;
        }
        cx.notify();
    }

    fn set_code_find_scope_menu(&mut self, open: bool, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view
            && view.find.scope_menu != open
        {
            view.find.scope_menu = open;
            cx.notify();
        }
    }

    pub(super) fn on_find_next(&mut self, _: &super::FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.find_again(1, window, cx);
    }

    pub(super) fn on_find_previous(&mut self, _: &super::FindPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.find_again(-1, window, cx);
    }

    /// Find next or previous: a step while find is open; with it closed, find opens again with the last query.
    fn find_again(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        match &self.view {
            View::Code(view) if view.find.open => self.code_find_step(delta, cx),
            View::Code(_) => self.reopen_code_find(window, cx),
            View::Chat if self.find.open => self.find_step(delta, cx),
            _ => self.open_find(window, cx),
        }
    }

    /// Open find with the window's last query in the field, at its newest match.
    fn reopen_code_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.find.code.query.clone();
        self.open_code_find(window, cx);
        let View::Code(view) = &self.view else { return };
        if last.is_empty() || view.find.query == last {
            return;
        }
        if let Some((input, _)) = &view.find.input {
            input.clone().update(cx, |state, cx| {
                state.set_value(last.clone(), window, cx);
                state.select_all(window, cx);
            });
        }
        self.code_find_typed(last, cx);
    }

    pub(super) fn code_find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let shifted = view.shifted;
        let find = &mut view.find;
        if find.matches.is_empty() {
            return;
        }
        let at = step(find.at(shifted).unwrap_or(0), find.matches.len(), delta);
        let found = find.matches[at];
        view.show_match(found);
        cx.notify();
    }

    /// Bring the matches up to date with the query and the transcript, read the older pages while there is text to
    /// find, and scroll to the match shown. Runs at the start of a frame.
    pub(super) fn refresh_code_find(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        if !view.find.active() {
            return;
        }
        // The whole session: the pages before the first one shown are read, one after another.
        if view.more && view.reading.is_none() && view.asked_before != view.start {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                if let Err(error) = this.update(cx, |this, cx| this.read_older_code(cx)) {
                    log::debug!("Find's page read outlived its window: {error}");
                }
            });
        }
        let mut hasher = DefaultHasher::new();
        (
            view.find.version,
            view.find.scope,
            view.blocks.len(),
            view.last_seq,
            view.start,
            view.shifted,
        )
            .hash(&mut hasher);
        let stamp = hasher.finish();
        // While a count for this query runs on the background executor, it finishes first: its end counts again.
        let waiting = view
            .find
            .counting
            .as_ref()
            .is_some_and(|(version, _)| *version == view.find.version);
        if stamp != view.find.stamp && !waiting {
            view.find.stamp = stamp;
            match count_matches(view, BACKGROUND_BYTES) {
                Counted::Done => {
                    if view.find.at(view.shifted).is_none()
                        && let Some(newest) = view.find.matches.last().copied()
                    {
                        view.show_match(newest);
                    }
                }
                Counted::Later(texts) => self.count_in_background(texts, cx),
            }
        }
        let View::Code(view) = &mut self.view else { return };
        if let Some(ix) = view.find.settle.take()
            && let Some(bounds) = view.list.bounds_for_item(ix)
            && bounds.size.height < view.list.viewport_bounds().size.height / 2.
        {
            reveal_bounds(&view.list, bounds);
        }
        if view.find.reveal > 0 {
            view.find.reveal -= 1;
            if reveal_shown(view, cx) {
                view.find.reveal = 0;
                view.find.settle = view.find.at(view.shifted).map(|at| view.find.matches[at].block);
            }
            cx.notify();
        }
    }

    /// Mark the matches in the answer at block `ix`, drawn now; take them away once find closes or moves on.
    pub(super) fn mark_code_text(&mut self, ix: usize, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let Some(Some(text)) = view.texts.get(ix).cloned() else {
            return;
        };
        let find = &mut view.find;
        let id = text.entity_id();
        let active = find.active() && find.holds(ix, Part::Answer);
        if !active {
            if find.painted.remove(&id).is_some() {
                text.update(cx, |state, cx| state.clear_range_highlights(cx));
            }
            return;
        }
        let shown = find.shown_in(ix, Part::Answer, view.shifted);
        let rendered = text.read(cx).rendered_text();
        let mut hasher = DefaultHasher::new();
        (find.version, shown, rendered.len()).hash(&mut hasher);
        let key = hasher.finish();
        if find.painted.get(&id).is_some_and(|(_, painted)| *painted == key) {
            return;
        }
        let drawn = find.compiled.ranges(rendered.as_str());
        let current = shown.and_then(|occurrence| place_of(&drawn, occurrence));
        let (plain, strong) = mark_colors();
        let highlights: Vec<RangeHighlight> = drawn
            .into_iter()
            .map(|range| {
                let color = if current.as_ref() == Some(&range) {
                    strong
                } else {
                    plain
                };
                RangeHighlight::new(range, color)
            })
            .collect();
        text.update(cx, |state, cx| {
            if let Err(error) = state.set_range_highlights(highlights, cx) {
                log::debug!("Find could not mark an answer: {error:?}");
            }
        });
        find.painted.insert(id, (text.downgrade(), key));
    }

    /// The bar over the transcript's top right, with the hand-off to the palette under it (`FindBar`).
    pub(super) fn render_code_find_bar(&self, view: &CodeView, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let find = &view.find;
        let searching = find.active() && (view.more || find.counting());
        let label = count_label(&find.query, find.at(view.shifted), find.matches.len(), searching);
        let in_scope: Vec<(Part, usize)> = find
            .counts
            .iter()
            .copied()
            .filter(|(part, _)| find.scope.holds(*part))
            .collect();
        let split = if find.active() {
            breakdown(&in_scope)
        } else {
            String::new()
        };
        // A narrow scope that holds nothing says what the others hold; a click there reads that scope.
        let others = if find.active() && !searching && find.matches.is_empty() && find.scope != Scope::Everywhere {
            other_scopes(&find.counts, find.scope)
        } else {
            Vec::new()
        };
        let elsewhere = (!others.is_empty()).then(|| {
            h_flex()
                .min_w(px(0.))
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child("No matches here ·")
                .children(others.into_iter().map(|(scope, count)| {
                    div()
                        .id(("find-elsewhere", scope as usize))
                        .flex_none()
                        .text_color(palette.muted)
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_code_find_scope(scope, cx)))
                        .child(format!("{count} in {}", scope.label()))
                }))
        });
        let scope_open = find.scope_menu;
        let current = find.scope;
        let scope_chip = div()
            .relative()
            .flex_none()
            .child(
                h_flex()
                    .id("find-scope")
                    .h(px(22.))
                    .px(px(6.))
                    .gap(px(4.))
                    .items_center()
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(current.label())
                    .child(glyph(Lucide::ChevronDown, palette.faint).size(px(12.)))
                    .menu_trigger(
                        scope_open,
                        cx,
                        |this: &Workspace| matches!(&this.view, View::Code(view) if view.find.scope_menu),
                        move |this, _, cx| this.set_code_find_scope_menu(!scope_open, cx),
                    ),
            )
            .when(scope_open, |chip| {
                chip.child(deferred(
                    menu_box("find-scope-menu", 220., palette)
                        .absolute()
                        .top(px(26.))
                        .left_0()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.set_code_find_scope_menu(false, cx)))
                        .children(Scope::ALL.into_iter().map(|scope| {
                            menu_row(
                                ("find-scope-row", scope as usize),
                                scope.label().into(),
                                None,
                                scope == current,
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.set_code_find_scope(scope, cx)))
                        })),
                ))
            });
        let handoff = h_flex()
            .id("find-handoff")
            .ml_auto()
            .flex_none()
            .px(px(6.))
            .py(px(2.))
            .gap(px(6.))
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(palette.faint)
            .cursor_pointer()
            .hover(|style| style.text_color(palette.muted))
            .on_click(cx.listener(|this, _, window, cx| this.search_all_sessions(window, cx)))
            .child(glyph(Lucide::Search, palette.faint).size(px(12.)))
            .child("Search all sessions…")
            .child(div().font_family("Geist Mono").text_size(px(11.)).child(palette_key()));
        // Where the matches are, so a count with most of them in tool output never looks wrong.
        let footer = h_flex()
            .mx(px(6.))
            .mb(px(6.))
            .gap(px(8.))
            .items_center()
            .child(scope_chip)
            .children(elsewhere)
            .when(!split.is_empty(), |row| {
                row.child(
                    div()
                        .min_w(px(0.))
                        .pl(px(6.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(split),
                )
            })
            .child(handoff);
        find_bar(
            Bar {
                input: find.input.as_ref().map(|(input, _)| input.clone()),
                none: !find.query.is_empty() && !searching && find.matches.is_empty(),
                label,
                empty: find.matches.is_empty(),
                step: |this: &mut Workspace, delta, cx| this.code_find_step(delta, cx),
                close: |this, window, cx| this.close_code_find(window, cx),
                footer: Some(footer.into_any_element()),
                options: Some(BarOptions {
                    options: find.options,
                    toggle: |this: &mut Workspace, toggle, cx| this.code_find_toggle(toggle, cx),
                    error: find.error.clone(),
                }),
            },
            palette,
            cx,
        )
        .into_any_element()
    }

    /// The palette, searching for what find has (`openPalette(find.typed)`).
    fn search_all_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else { return };
        let query = view.find.query.clone();
        self.close_code_find(window, cx);
        self.open_palette_with(&query, window, cx);
    }
}

impl Workspace {
    /// Count `texts` with the query as it is now on the background executor, then count the transcript again from the
    /// cache. A result for an older query is dropped.
    fn count_in_background(&mut self, texts: Vec<(CacheKey, String)>, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let find = &mut view.find;
        let version = find.version;
        let query = find.compiled.clone();
        let count = cx.background_executor().spawn(async move {
            texts
                .into_iter()
                .map(|(key, text)| (key, (text.len(), query.ranges(&text).len())))
                .collect::<Vec<_>>()
        });
        let task = cx.spawn(async move |this, cx| {
            let counted = count.await;
            let landed = this.update(cx, |this, cx| {
                let View::Code(view) = &mut this.view else { return };
                let find = &mut view.find;
                if find.version != version {
                    return;
                }
                find.cache.extend(counted);
                find.counting = None;
                // Counted again at the next frame, from the cache.
                find.stamp = 0;
                cx.notify();
            });
            if let Err(error) = landed {
                log::debug!("Find's count outlived its window: {error}");
            }
        });
        find.counting = Some((version, task));
    }
}

/// Scroll the match shown into view. False while its answer's text view is not made or laid out yet.
fn reveal_shown(view: &mut CodeView, cx: &mut App) -> bool {
    let Some((anchor, part, occurrence)) = view.find.shown else {
        return true;
    };
    let Ok(ix) = usize::try_from(anchor + view.shifted as isize) else {
        return true;
    };
    // A list following its end would snap back to it: it stops there, and follows again once read to the end.
    view.list.pause_following_tail();
    view.list.scroll_to_reveal_item(ix);
    match view.blocks.get(ix).map(Block::inner) {
        Some(Block::Text(_)) if part == Part::Answer => {
            let Some(Some(text)) = view.texts.get(ix) else {
                return false;
            };
            let rendered = text.read(cx).rendered_text();
            if rendered.is_empty() {
                return false;
            }
            let Some(range) = place_of(&view.find.compiled.ranges(rendered.as_str()), occurrence) else {
                // Drawn without the text (a link's address): showing its block shows where it is.
                return true;
            };
            text.update(cx, |state, cx| {
                if let Err(error) = state.reveal_range(range, cx) {
                    log::debug!("Find could not scroll to a match: {error:?}");
                }
            });
            true
        }
        // A block find just opened is laid out at the next frame: scroll again until it is.
        _ => view.list.bounds_for_item(ix).is_some(),
    }
}

/// Ctrl+F, or Cmd+F on macOS.
fn key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘F" } else { "Ctrl+F" }
}

/// The palette's key.
fn palette_key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }
}
