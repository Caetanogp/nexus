//! What the interface keeps between launches: the zoom, reduce motion, the theme, the last light or dark, the chat
//! width, the transparency and the language. The ui reads and writes them through [`Saved`], which the app installs at start
//! (`services/ui_saved.rs`). So the ui never reads a settings file itself, and it can leave for a crate of its own
//! (ARCHITECTURE.md, "Plan for step 4").

use std::sync::{Mutex, OnceLock};

use nexus_desktop_core::chat_width::ChatWidth;

/// Where the interface's choices are kept. A save that can be refused answers why, for the person.
pub trait Saved: Send + Sync {
    /// The system's last light (false) or dark (true) the app saw; None before the first.
    fn last_appearance_dark(&self) -> Option<bool>;
    fn save_last_appearance_dark(&self, dark: bool);
    /// Settings › Appearance's text size: 1 is 100%.
    fn zoom(&self) -> f32;
    fn save_zoom(&self, zoom: f32);
    /// Settings › Appearance's "Reduce motion".
    fn reduce_motion(&self) -> bool;
    fn save_reduce_motion(&self, on: bool) -> Result<(), String>;
    /// The theme chosen on this computer (`light`, `dark`); None follows the system.
    fn theme(&self) -> Option<String>;
    fn chat_width(&self) -> Option<ChatWidth>;
    fn save_chat_width(&self, width: ChatWidth) -> Result<(), String>;
    /// Settings › Appearance's transparency level (`frost.rs`), and its Fine-tune values (see-through, blur).
    fn transparency(&self) -> Option<String>;
    fn transparency_values(&self) -> (Option<u64>, Option<u64>);
    fn save_transparency(&self, level: &str, see_through: u8, blur: u8) -> Result<(), String>;
    /// The interface's language; None follows the computer.
    fn language(&self) -> Option<String>;
    fn save_language(&self, code: Option<String>) -> Result<(), String>;
}

static STORE: OnceLock<&'static dyn Saved> = OnceLock::new();

/// Keep the choices in `store` from now on. The first install wins; call it before the ui reads a choice.
pub fn install(store: &'static dyn Saved) {
    STORE.get_or_init(|| store);
}

/// The installed store; until one is, the choices live in memory for this process.
pub fn saved() -> &'static dyn Saved {
    STORE.get().copied().unwrap_or(&MEMORY)
}

/// Choices kept in memory only.
struct Memory(Mutex<Values>);

struct Values {
    last_appearance_dark: Option<bool>,
    zoom: f32,
    reduce_motion: bool,
    chat_width: Option<ChatWidth>,
    transparency: Option<(String, u8, u8)>,
    language: Option<String>,
}

static MEMORY: Memory = Memory(Mutex::new(Values {
    last_appearance_dark: None,
    zoom: 1.,
    reduce_motion: false,
    chat_width: None,
    transparency: None,
    language: None,
}));

impl Memory {
    fn with<T>(&self, f: impl FnOnce(&mut Values) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

impl Saved for Memory {
    fn last_appearance_dark(&self) -> Option<bool> {
        self.with(|values| values.last_appearance_dark)
    }
    fn save_last_appearance_dark(&self, dark: bool) {
        self.with(|values| values.last_appearance_dark = Some(dark));
    }
    fn zoom(&self) -> f32 {
        self.with(|values| values.zoom)
    }
    fn save_zoom(&self, zoom: f32) {
        self.with(|values| values.zoom = zoom);
    }
    fn reduce_motion(&self) -> bool {
        self.with(|values| values.reduce_motion)
    }
    fn save_reduce_motion(&self, on: bool) -> Result<(), String> {
        self.with(|values| values.reduce_motion = on);
        Ok(())
    }
    fn theme(&self) -> Option<String> {
        None
    }
    fn chat_width(&self) -> Option<ChatWidth> {
        self.with(|values| values.chat_width)
    }
    fn save_chat_width(&self, width: ChatWidth) -> Result<(), String> {
        self.with(|values| values.chat_width = Some(width));
        Ok(())
    }
    fn transparency(&self) -> Option<String> {
        self.with(|values| values.transparency.as_ref().map(|(level, _, _)| level.clone()))
    }
    fn transparency_values(&self) -> (Option<u64>, Option<u64>) {
        self.with(|values| match &values.transparency {
            Some((_, see_through, blur)) => (Some(u64::from(*see_through)), Some(u64::from(*blur))),
            None => (None, None),
        })
    }
    fn save_transparency(&self, level: &str, see_through: u8, blur: u8) -> Result<(), String> {
        self.with(|values| values.transparency = Some((level.to_string(), see_through, blur)));
        Ok(())
    }
    fn language(&self) -> Option<String> {
        self.with(|values| values.language.clone())
    }
    fn save_language(&self, code: Option<String>) -> Result<(), String> {
        self.with(|values| values.language = code);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memory keeps what it was given, and starts at the defaults a missing settings file gives.
    #[test]
    fn memory_keeps_each_choice() {
        let memory = Memory(Mutex::new(Values {
            last_appearance_dark: None,
            zoom: 1.,
            reduce_motion: false,
            chat_width: None,
            transparency: None,
            language: None,
        }));
        assert_eq!(
            (memory.zoom(), memory.reduce_motion(), memory.theme()),
            (1., false, None)
        );
        memory.save_last_appearance_dark(true);
        memory.save_zoom(1.2);
        memory.save_reduce_motion(true).expect("kept");
        memory.save_chat_width(ChatWidth::default()).expect("kept");
        memory.save_language(Some("pt-BR".into())).expect("kept");
        memory.save_transparency("custom", 40, 12).expect("kept");
        assert_eq!(memory.last_appearance_dark(), Some(true));
        assert_eq!(memory.zoom(), 1.2);
        assert!(memory.reduce_motion());
        assert_eq!(memory.chat_width(), Some(ChatWidth::default()));
        assert_eq!(memory.language().as_deref(), Some("pt-BR"));
        assert_eq!(memory.transparency().as_deref(), Some("custom"));
        assert_eq!(memory.transparency_values(), (Some(40), Some(12)));
    }
}
