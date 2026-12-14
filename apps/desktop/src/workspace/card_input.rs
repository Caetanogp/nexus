//! Input shared across the dock's action and session-start cards.
use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, Window};
use nexus_workbench::session_choice::{ChoiceKey, Preference, shortcut};
use std::{cell::Cell, rc::Rc};

pub(super) struct CardInput {
    native: Rc<Cell<bool>>,
    pub(super) presenting: bool,
    keys: Keys,
    pub(super) repeat: Repeat,
}

#[derive(Default)]
struct Keys {
    fresh: bool,
    enter: bool,
    escape: bool,
}

fn next_draw(window: &Window, flag: Rc<Cell<bool>>) {
    window.before_next_native_draw(move |_, _| flag.set(true));
}

impl CardInput {
    pub(super) fn new(window: &Window) -> Self {
        let native = Rc::default();
        next_draw(window, Rc::clone(&native));
        Self {
            native,
            presenting: false,
            keys: Keys::default(),
            repeat: Repeat::for_window(window),
        }
    }

    // GPUI also draws during key dispatch. Only a native draw presents before input resumes.
    pub(super) fn begin_draw(&mut self, window: &Window) {
        self.presenting = self.native.take();
        if self.presenting {
            next_draw(window, self.native.clone());
        }
    }

    pub(super) fn blur(&mut self) {
        // Blur does not prove a release. On X11 a release elsewhere can cost the first press back.
        self.keys.fresh = false;
        if self.repeat == Repeat::Native {
            self.keys = Keys::default();
        }
    }

    // Observe physical keys before the composer or a menu handles them. Modifiers may change mid-press.
    pub(super) fn press(&mut self, keystroke: &Keystroke) {
        let down = match keystroke.key.as_str() {
            "enter" => &mut self.keys.enter,
            "escape" => &mut self.keys.escape,
            _ => return,
        };
        let repeated = std::mem::replace(down, true);
        self.keys.fresh = !repeated || self.repeat != Repeat::UntilRelease;
    }

    pub(super) fn release(&mut self, event: &KeyUpEvent) {
        match event.keystroke.key.as_str() {
            "enter" => self.keys.enter = false,
            "escape" => self.keys.escape = false,
            _ => {}
        }
    }

    pub(super) fn answer(&mut self, event: &KeyDownEvent, cx: &mut gpui_kit::App) -> Option<Preference> {
        let mods = event.keystroke.modifiers;
        let choice = shortcut(ChoiceKey {
            key: &event.keystroke.key,
            control: mods.control,
            command: mods.platform,
            alt: mods.alt,
            shift: mods.shift,
            ..Default::default()
        })?;
        cx.stop_propagation();
        (std::mem::take(&mut self.keys.fresh) && !event.is_held).then_some(choice)
    }
}

/// X11 sends unmarked repeated downs. Native repeat flags let other platforms recover from missing key-ups.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Repeat {
    Native,
    UntilRelease,
}

impl Repeat {
    #[cfg(target_os = "linux")]
    fn for_window(window: &Window) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Wayland(_)) => Self::Native,
            _ => Self::UntilRelease,
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn for_window(_: &Window) -> Self {
        Self::Native
    }
}
