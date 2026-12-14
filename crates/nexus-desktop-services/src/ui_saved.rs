//! The interface's choices in this app's settings files (`ui/saved.rs`): the zoom, reduce motion, the theme and the
//! last appearance in this build's `settings.json` (`paths.rs`), the chat width and the language in the settings the
//! Nexus app shares (`desktop_settings.rs`). `main` installs it before the ui reads a choice.

use nexus_desktop_core::chat_width::ChatWidth;

use nexus_desktop_ui::saved::Saved;

pub struct Files;

impl Saved for Files {
    fn last_appearance_dark(&self) -> Option<bool> {
        crate::paths::last_appearance_dark()
    }
    fn save_last_appearance_dark(&self, dark: bool) {
        crate::paths::save_last_appearance_dark(dark);
    }
    fn zoom(&self) -> f32 {
        crate::paths::zoom()
    }
    fn save_zoom(&self, zoom: f32) {
        crate::paths::save_zoom(zoom);
    }
    fn reduce_motion(&self) -> bool {
        crate::paths::reduce_motion()
    }
    fn save_reduce_motion(&self, on: bool) -> Result<(), String> {
        crate::paths::save_reduce_motion(on)
    }
    fn theme(&self) -> Option<String> {
        crate::paths::app_settings().theme
    }
    fn chat_width(&self) -> Option<ChatWidth> {
        crate::desktop_settings::load().chat_width
    }
    fn save_chat_width(&self, width: ChatWidth) -> Result<(), String> {
        crate::desktop_settings::update(|settings| {
            settings.chat_width = Some(width);
            Ok(())
        })
        .map(|_| ())
    }
    fn transparency(&self) -> Option<String> {
        crate::paths::transparency()
    }
    fn transparency_values(&self) -> (Option<u64>, Option<u64>) {
        crate::paths::transparency_values()
    }
    fn save_transparency(&self, level: &str, see_through: u8, blur: u8) -> Result<(), String> {
        crate::paths::save_transparency(level, see_through, blur)
    }
    fn language(&self) -> Option<String> {
        crate::desktop_settings::load().language
    }
    fn save_language(&self, code: Option<String>) -> Result<(), String> {
        crate::desktop_settings::update(|settings| {
            settings.language = code;
            Ok(())
        })
        .map(|_| ())
    }
}

/// Install [`Files`] as the interface's store (`ui::saved::install`).
pub fn install() {
    nexus_desktop_ui::saved::install(&Files);
}

#[cfg(test)]
mod tests {
    /// With the files installed, what the ui saves lands in this build's settings file, and what the file says is
    /// what the ui reads.
    #[test]
    fn the_ui_reads_and_writes_the_settings_file() {
        let _settings = crate::paths::IsolatedAppSettings::new();
        let saved = nexus_desktop_ui::saved::saved();
        saved.save_zoom(1.3);
        assert_eq!(crate::paths::zoom(), 1.3, "the file keeps the ui's zoom");
        saved.save_reduce_motion(true).expect("saved");
        assert!(crate::paths::reduce_motion());
        crate::paths::save_last_appearance_dark(true);
        assert_eq!(saved.last_appearance_dark(), Some(true), "the ui reads the file");
        saved.save_transparency("custom", 40, 12).expect("saved");
        assert_eq!(crate::paths::transparency().as_deref(), Some("custom"));
        assert_eq!(crate::paths::transparency_values(), (Some(40), Some(12)));
    }
}
