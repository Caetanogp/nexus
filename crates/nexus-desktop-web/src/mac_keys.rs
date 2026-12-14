//! A key as macOS gives it to Chromium, and the Edit menu's shortcuts. CEF on macOS builds an `NSEvent` from a key
//! event's native key code and character, and ignores its Windows code. An event with no character is a modifier
//! change there. So Backspace, Enter, the arrows and Cmd shortcuts need AppKit's code and character to reach the page
//! (`keys.rs`). Chromium on macOS also leaves Cmd+C, Cmd+V and the rest to the browser's Edit menu, which the web host
//! does not have: its keyboard handler runs them (`handlers.rs`).

use gpui_kit::Keystroke;

/// Named keys: GPUI's name, AppKit's virtual key code (`kVK_*`) and the character `NSEvent.characters` holds.
const NAMED: [(&str, i32, u16); 26] = [
    ("backspace", 0x33, 0x7F),
    ("tab", 0x30, 0x09),
    ("enter", 0x24, 0x0D),
    ("escape", 0x35, 0x1B),
    ("space", 0x31, 0x20),
    ("delete", 0x75, 0xF728),
    ("home", 0x73, 0xF729),
    ("end", 0x77, 0xF72B),
    ("pageup", 0x74, 0xF72C),
    ("pagedown", 0x79, 0xF72D),
    ("up", 0x7E, 0xF700),
    ("down", 0x7D, 0xF701),
    ("left", 0x7B, 0xF702),
    ("right", 0x7C, 0xF703),
    ("f1", 0x7A, 0xF704),
    ("f2", 0x78, 0xF705),
    ("f3", 0x63, 0xF706),
    ("f4", 0x76, 0xF707),
    ("f5", 0x60, 0xF708),
    ("f6", 0x61, 0xF709),
    ("f7", 0x62, 0xF70A),
    ("f8", 0x64, 0xF70B),
    ("f9", 0x65, 0xF70C),
    ("f10", 0x6D, 0xF70D),
    ("f11", 0x67, 0xF70E),
    ("f12", 0x6F, 0xF70F),
];

/// The keys that type a character, by the character on a US keyboard, and their virtual key code.
// ponytail: a US layout's positions, since GPUI does not pass the physical key. On another layout the page's
// `KeyboardEvent.code` can name the wrong key; `key` and the text stay right.
const ANSI: [(char, i32); 47] = [
    ('a', 0x00),
    ('s', 0x01),
    ('d', 0x02),
    ('f', 0x03),
    ('h', 0x04),
    ('g', 0x05),
    ('z', 0x06),
    ('x', 0x07),
    ('c', 0x08),
    ('v', 0x09),
    ('b', 0x0B),
    ('q', 0x0C),
    ('w', 0x0D),
    ('e', 0x0E),
    ('r', 0x0F),
    ('y', 0x10),
    ('t', 0x11),
    ('1', 0x12),
    ('2', 0x13),
    ('3', 0x14),
    ('4', 0x15),
    ('6', 0x16),
    ('5', 0x17),
    ('=', 0x18),
    ('9', 0x19),
    ('7', 0x1A),
    ('-', 0x1B),
    ('8', 0x1C),
    ('0', 0x1D),
    (']', 0x1E),
    ('o', 0x1F),
    ('u', 0x20),
    ('[', 0x21),
    ('i', 0x22),
    ('p', 0x23),
    ('l', 0x25),
    ('j', 0x26),
    ('\'', 0x27),
    ('k', 0x28),
    (';', 0x29),
    ('\\', 0x2A),
    (',', 0x2B),
    ('/', 0x2C),
    ('n', 0x2D),
    ('m', 0x2E),
    ('.', 0x2F),
    ('`', 0x32),
];

/// AppKit's virtual key code and character for a key's down and up events. A key with neither stays (0, 0).
pub(super) fn appkit(keystroke: &Keystroke) -> (i32, u16) {
    if let Some((_, code, character)) = NAMED.iter().find(|(name, ..)| *name == keystroke.key) {
        return (*code, *character);
    }
    let mut chars = keystroke.key.chars();
    let own = chars.next().filter(|_| chars.next().is_none());
    // With Cmd or Ctrl held, GPUI has no typed text: the character is the key's own, as AppKit gives it.
    let character = match keystroke.key_char.as_deref() {
        Some(text) => text.encode_utf16().next().unwrap_or(0),
        None => own.map_or(0, |key| key.encode_utf16(&mut [0; 2])[0]),
    };
    let code = ANSI
        .iter()
        .find(|(on, _)| Some(*on) == own)
        .map_or(0, |(_, code)| *code);
    (code, character)
}

/// A command of the Mac Edit menu.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The Edit menu's command for a key the page did not handle, by its CEF flags and Windows key code: Cmd+Z, Cmd+Shift+Z,
/// Cmd+X, Cmd+C, Cmd+V and Cmd+A.
#[cfg(any(target_os = "macos", test))]
pub(super) fn edit(modifiers: u32, code: i32) -> Option<Edit> {
    use super::keys::{ALT, COMMAND, CONTROL, SHIFT};
    let held = modifiers & (SHIFT | CONTROL | ALT | COMMAND);
    let shift = held == COMMAND | SHIFT;
    if held != COMMAND && !shift {
        return None;
    }
    let key = u8::try_from(code).ok()?;
    Some(match (key, shift) {
        (b'Z', false) => Edit::Undo,
        (b'Z', true) => Edit::Redo,
        (b'X', false) => Edit::Cut,
        (b'C', false) => Edit::Copy,
        (b'V', false) => Edit::Paste,
        (b'A', false) => Edit::SelectAll,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Edit, appkit, edit};
    use crate::keys::{COMMAND, CONTROL, SHIFT};
    use gpui_kit::Keystroke;

    fn stroke(text: &'static str, typed: Option<&str>) -> Keystroke {
        Keystroke {
            key_char: typed.map(Into::into),
            ..Keystroke::parse(text).unwrap()
        }
    }

    #[test]
    fn named_keys_have_appkit_codes_and_characters() {
        assert_eq!(appkit(&stroke("backspace", None)), (0x33, 0x7F));
        assert_eq!(appkit(&stroke("enter", None)), (0x24, 0x0D));
        assert_eq!(appkit(&stroke("left", None)), (0x7B, 0xF702));
        assert_eq!(appkit(&stroke("f5", None)), (0x60, 0xF708));
    }

    #[test]
    fn a_typed_key_keeps_its_text() {
        assert_eq!(appkit(&stroke("a", Some("a"))), (0x00, 'a' as u16));
        assert_eq!(appkit(&stroke("shift-a", Some("A"))), (0x00, 'A' as u16));
        assert_eq!(appkit(&stroke("/", Some("/"))), (0x2C, '/' as u16));
    }

    #[test]
    fn a_shortcut_without_text_has_its_key_character() {
        assert_eq!(appkit(&stroke("cmd-c", None)), (0x08, 'c' as u16));
        assert_eq!(appkit(&stroke("cmd-v", None)), (0x09, 'v' as u16));
    }

    #[test]
    fn an_unknown_key_has_nothing() {
        assert_eq!(appkit(&stroke("f20", None)), (0, 0));
    }

    #[test]
    fn edit_shortcuts_are_cmd_only() {
        assert_eq!(edit(COMMAND, 'C' as i32), Some(Edit::Copy));
        assert_eq!(edit(COMMAND, 'V' as i32), Some(Edit::Paste));
        assert_eq!(edit(COMMAND, 'X' as i32), Some(Edit::Cut));
        assert_eq!(edit(COMMAND, 'A' as i32), Some(Edit::SelectAll));
        assert_eq!(edit(COMMAND, 'Z' as i32), Some(Edit::Undo));
        assert_eq!(edit(COMMAND | SHIFT, 'Z' as i32), Some(Edit::Redo));
        assert_eq!(edit(COMMAND | SHIFT, 'C' as i32), None);
        assert_eq!(edit(CONTROL, 'C' as i32), None);
        assert_eq!(edit(0, 'C' as i32), None);
    }
}
