//! Input shared across the dock's action and session-start cards.
use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, Window};
use nexus_workbench::session_choice::{ChoiceKey, Preference, shortcut};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(crate) struct CardInput {
    native: Rc<Cell<bool>>,
    presenting: Rc<Cell<bool>>,
    keys: Rc<Cell<Keys>>,
    pub(super) repeat: Repeat,
}

#[derive(Clone, Copy, Default)]
struct Keys {
    fresh: Option<Key>,
    enter: bool,
    escape: bool,
    space: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Enter,
    Escape,
    Space,
}

impl Key {
    fn from(stroke: &Keystroke) -> Option<Self> {
        match stroke.key.as_str() {
            "enter" => Some(Self::Enter),
            "escape" => Some(Self::Escape),
            "space" => Some(Self::Space),
            _ => None,
        }
    }

    fn down(self, keys: &mut Keys) -> &mut bool {
        match self {
            Self::Enter => &mut keys.enter,
            Self::Escape => &mut keys.escape,
            Self::Space => &mut keys.space,
        }
    }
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
            presenting: Rc::default(),
            keys: Rc::default(),
            repeat: Repeat::for_window(window),
        }
    }

    // GPUI also draws during key dispatch. Only a native draw presents before input resumes.
    pub(super) fn begin_draw(&mut self, window: &Window) {
        self.presenting.set(self.native.take());
        if self.presenting() {
            next_draw(window, self.native.clone());
        }
    }

    pub(super) fn presenting(&self) -> bool {
        self.presenting.get()
    }

    pub(super) fn blur(&mut self) {
        let mut keys = self.keys.get();
        // Blur does not prove a release. On X11 a release elsewhere can cost the first press back.
        keys.fresh = None;
        if self.repeat == Repeat::Native {
            keys = Keys::default();
        }
        self.keys.set(keys);
    }

    // Observe physical keys before a menu or a field handles them.
    pub(super) fn press(&mut self, keystroke: &Keystroke) {
        let Some(key) = Key::from(keystroke) else { return };
        let mut keys = self.keys.get();
        let repeated = std::mem::replace(key.down(&mut keys), true);
        keys.fresh = (!repeated || self.repeat != Repeat::UntilRelease).then_some(key);
        self.keys.set(keys);
    }

    pub(super) fn release(&mut self, event: &KeyUpEvent) {
        if let Some(key) = Key::from(&event.keystroke) {
            let mut keys = self.keys.get();
            *key.down(&mut keys) = false;
            self.keys.set(keys);
        }
    }

    pub(super) fn take_fresh(&self, event: &KeyDownEvent) -> bool {
        let mut keys = self.keys.get();
        let fresh = keys.fresh.take();
        self.keys.set(keys);
        !event.is_held && fresh.is_some() && fresh == Key::from(&event.keystroke)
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
        self.take_fresh(event).then_some(choice)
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

#[cfg(test)]
#[test]
fn a_new_card_requires_a_fresh_window_press_even_when_x11_does_not_mark_repeat() {
    let mut window_input = CardInput {
        native: Rc::default(),
        presenting: Rc::default(),
        keys: Rc::default(),
        repeat: Repeat::UntilRelease,
    };
    for key in ["enter", "space"] {
        let key = Keystroke::parse(key).unwrap();
        let event = KeyDownEvent {
            keystroke: key.clone(),
            is_held: false,
            prefer_character_input: false,
        };
        window_input.press(&key);
        let new_card = window_input.clone();
        window_input.press(&key);
        assert!(!new_card.take_fresh(&event));
        window_input.release(&KeyUpEvent { keystroke: key.clone() });
        window_input.press(&key);
        assert!(new_card.take_fresh(&event));
        assert!(!new_card.take_fresh(&event));
    }
}
