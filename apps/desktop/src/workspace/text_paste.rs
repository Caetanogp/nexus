//! Large Code-composer pastes become files. The rules (size line, name, Shift paste key) are
//! `nexus_desktop_services::text_paste`.

use crate::workspace::overlay::OverlaySlot;

use gpui_kit::*;

use super::{View, Workspace};
use crate::attachments;
pub(super) use crate::services::text_paste::{paste_as_text_key, pasted_text_file};

impl Workspace {
    /// True only when this Code composer's text paste became an attachment.
    pub(super) fn paste_large_text(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        if !matches!(self.view, View::Code(_) | View::NewCode) || !self.composer_shown() {
            return false;
        }
        let Some(file) = pasted_text_file(item, self.draft.all().map(|file| file.name.as_str())) else {
            return false;
        };
        // This only checks and wraps bytes already in memory. No disk I/O or image preparation runs here.
        let prepared = attachments::prepare(vec![file]);
        self.composer.edit(cx, |composer, _| {
            composer.note = attachments::merge(&mut self.draft, prepared).map(Into::into)
        });
        cx.notify();
        true
    }

    /// Insert clipboard text directly so Shift+V cannot become a file or paste twice through a platform binding.
    pub(super) fn paste_as_text(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !paste_as_text_key(key)
            || !self.composer_shown()
            || self.overlay.image_viewer().is_some()
            || self.open_secret_request().is_some()
            || matches!(&self.view, View::Code(view) if crate::code::pending_approval(&view.blocks).is_some())
            || !self.composer.text.focus_handle(cx).is_focused(window)
        {
            return false;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.composer
                .text
                .update(cx, |state, cx| state.replace(text, window, cx));
            let empty = self.composer.text.read(cx).value().trim().is_empty();
            self.composer.edit(cx, |composer, _| composer.empty = empty);
            cx.notify();
        }
        true
    }
}
