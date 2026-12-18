//! Vim mode in IDE mode's editor: the "Vim mode" setting, the keys, and the mode line. The rules are in `vim.rs`.
//! Keys reach vim before the editor's own bindings (`App::intercept_keystrokes`), so Normal mode's letters never type.

use gpui_kit::component::h_flex;
use gpui_kit::component::input::{EditorState, Redo, Search, Undo};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Files;
use super::vim::{Command, Key, Step};
use crate::palette::Palette;
use crate::services::desktop_settings::Changed;

impl Files {
    /// Follow the "Vim mode" setting, and read keys before the editor does.
    pub(super) fn watch_vim(cx: &mut Context<Self>) -> [Subscription; 2] {
        if crate::services::config::ide_beta_enabled() {
            let read = Changed::revision(cx);
            cx.spawn(async move |files, cx| {
                let settings = cx
                    .background_executor()
                    .spawn(async { crate::services::desktop_settings::load() })
                    .await;
                files
                    .update(cx, |files, cx| {
                        // A setting saved meanwhile already came through the observer.
                        if Changed::revision(cx) == read {
                            files.set_vim(settings.vim_on(), cx);
                        }
                    })
                    .ok();
            })
            .detach();
        }
        let setting = cx.observe_global::<Changed>(|files, cx| {
            let on = cx.global::<Changed>().settings.vim_on();
            files.set_vim(on, cx);
        });
        let files = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            files
                .update(cx, |files, cx| files.vim_key(&event.keystroke, window, cx))
                .ok();
        });
        [setting, keys]
    }

    fn set_vim(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.vim_on != on {
            self.vim_on = on;
            self.vim.reset();
            cx.notify();
        }
    }

    /// The editor vim drives: IDE mode's open file, while it is one the person can edit.
    fn vim_editor(&self, cx: &App) -> Option<Entity<EditorState>> {
        if !self.ide || !self.vim_on || !self.is_current() {
            return None;
        }
        self.tabs.current()?.read(cx).editable_code().cloned()
    }

    fn vim_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.vim_editor(cx) else {
            return;
        };
        if !editor.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(key) = key(keystroke) else {
            return;
        };
        if self.vim_for != Some(editor.entity_id()) {
            self.vim_for = Some(editor.entity_id());
            self.vim.reset();
        }
        let label = self.vim.label();
        let step = {
            let editor = editor.read(cx);
            self.vim.key(
                key,
                &editor.value(),
                editor.selected_range(),
                editor.is_selection_reversed(),
            )
        };
        if self.vim.label() != label {
            cx.notify();
        }
        if step.pass {
            return;
        }
        cx.stop_propagation();
        apply(&editor, step, window, cx);
    }

    /// The mode line under the editor while vim drives it.
    pub(super) fn render_vim(&self, palette: Palette, cx: &App) -> Option<AnyElement> {
        self.vim_editor(cx)?;
        Some(
            h_flex()
                .id("vim-mode")
                .debug_selector(|| "vim-mode".into())
                .flex_none()
                .h(px(22.))
                .px(px(crate::INSET))
                .text_size(px(11.))
                .font_family(crate::tokens::CODE_FONT)
                .text_color(palette.faint)
                .child(self.vim.label())
                .into_any_element(),
        )
    }
}

/// The vim key for a keystroke. None leaves it to the editor: Cmd and Option shortcuts, and keys vim does not read.
fn key(keystroke: &Keystroke) -> Option<Key> {
    let modifiers = &keystroke.modifiers;
    if modifiers.platform || modifiers.alt {
        return None;
    }
    if modifiers.control {
        return match keystroke.key.as_str() {
            "r" => Some(Key::Redo),
            "[" => Some(Key::Escape),
            _ => None,
        };
    }
    Some(match keystroke.key.as_str() {
        "escape" => Key::Escape,
        "left" => Key::Arrow('h'),
        "down" => Key::Arrow('j'),
        "up" => Key::Arrow('k'),
        "right" => Key::Arrow('l'),
        "enter" | "tab" | "backspace" | "delete" => Key::Edit,
        _ => {
            let mut typed = keystroke.key_char.as_deref()?.chars();
            let c = typed.next()?;
            if typed.next().is_some() {
                return None;
            }
            Key::Char(c)
        }
    })
}

fn apply(editor: &Entity<EditorState>, step: Step, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        if let Some((range, text)) = step.edit {
            editor.set_selected_range(range, cx);
            editor.replace(text, window, cx);
        }
        if let Some((range, reversed)) = step.select {
            editor.set_selected_range_with_direction(range, reversed, cx);
        }
    });
    let Some(command) = step.command else {
        return;
    };
    let action: Box<dyn Action> = match command {
        Command::Undo => Box::new(Undo),
        Command::Redo => Box::new(Redo),
        Command::Search => Box::new(Search),
    };
    window.dispatch_action(action, cx);
    if command != Command::Search {
        // Vim leaves a caret where the change was, not a selection.
        let editor = editor.downgrade();
        window.defer(cx, move |_, cx| {
            editor
                .update(cx, |editor, cx| {
                    let start = editor.selected_range().start;
                    editor.set_selected_range(start..start, cx);
                })
                .ok();
        });
    }
}
