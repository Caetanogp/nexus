//! Orders explicit Copy actions across Desktop windows.

use std::rc::{Rc, Weak};

use gpui_kit::{App, ClipboardItem, Global, Image, SharedString, WindowId};

struct Pending {
    window: WindowId,
    token: Weak<()>,
}

impl Global for Pending {}

pub struct Intent {
    token: Rc<()>,
    write_generation: u64,
}

impl Intent {
    pub fn begin(window: WindowId, cx: &mut App) -> Self {
        let token = Rc::new(());
        cx.set_global(Pending {
            window,
            token: Rc::downgrade(&token),
        });
        Self {
            token,
            write_generation: cx.clipboard_write_generation(),
        }
    }

    pub fn finish(self, text: SharedString, cx: &mut App) {
        if self.write_generation == cx.clipboard_write_generation()
            && cx
                .try_global::<Pending>()
                .is_some_and(|pending| pending.token.ptr_eq(&Rc::downgrade(&self.token)))
        {
            write(text.to_string(), cx);
        }
    }
}

pub fn cancel(cx: &mut App) {
    if cx.has_global::<Pending>() {
        cx.global_mut::<Pending>().token = Weak::new();
    }
}

pub fn cancel_window(window: WindowId, cx: &mut App) {
    if cx
        .try_global::<Pending>()
        .is_some_and(|pending| pending.window == window)
    {
        cancel(cx);
    }
}

pub fn write(text: String, cx: &mut App) {
    cancel(cx);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

/// Put an image on the clipboard, in its own format.
pub fn write_image(image: &Image, cx: &mut App) {
    cancel(cx);
    cx.write_to_clipboard(ClipboardItem::new_image(image));
}
