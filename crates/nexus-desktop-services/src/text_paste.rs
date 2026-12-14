//! Large composer pastes become files: the size line, the file's name and the Shift paste key. The composers that
//! take the file (Code, side chat) live in the app.

use std::sync::Arc;

use gpui_kit::{ClipboardItem, Keystroke};

use crate::attachments::{Incoming, Source};

const PASTED_TEXT_BYTES: usize = 32 * 1024;

fn attaches_as_file(text: &str) -> bool {
    text.len() >= PASTED_TEXT_BYTES
}

fn pasted_name<'a>(taken: impl Iterator<Item = &'a str>) -> String {
    let taken: std::collections::HashSet<String> = taken.map(str::to_ascii_lowercase).collect();
    for n in 1.. {
        let name = if n == 1 {
            "pasted-text.txt".to_string()
        } else {
            format!("pasted-text-{n}.txt")
        };
        if !taken.contains(&name) {
            return name;
        }
    }
    unreachable!()
}

pub fn paste_as_text_key(key: &Keystroke) -> bool {
    let m = &key.modifiers;
    key.key.eq_ignore_ascii_case("v")
        && m.shift
        && !m.alt
        && if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        }
}

/// One large text paste, named against the receiving composer's current draft.
pub fn pasted_text_file<'a>(item: &ClipboardItem, taken: impl Iterator<Item = &'a str>) -> Option<Incoming> {
    let text = item.text().filter(|text| attaches_as_file(text))?;
    Some(Incoming {
        name: pasted_name(taken),
        size: text.len() as u64,
        media_type: None,
        source: Source::Bytes(Arc::new(text.into_bytes())),
    })
}

#[cfg(test)]
mod tests {
    use super::{PASTED_TEXT_BYTES, attaches_as_file, paste_as_text_key, pasted_name};
    use gpui_kit::Keystroke;

    #[test]
    fn threshold_counts_utf8_bytes_and_includes_exactly_32_kib() {
        assert!(!attaches_as_file(&"x".repeat(PASTED_TEXT_BYTES - 1)));
        assert!(attaches_as_file(&"x".repeat(PASTED_TEXT_BYTES)));
        assert!(attaches_as_file(&"界".repeat(PASTED_TEXT_BYTES / 3 + 1)));
    }

    #[test]
    fn names_avoid_existing_files_without_case_sensitivity() {
        assert_eq!(pasted_name([].into_iter()), "pasted-text.txt");
        assert_eq!(
            pasted_name(["PASTED-TEXT.TXT", "pasted-text-2.txt"].into_iter()),
            "pasted-text-3.txt"
        );
        assert_eq!(
            pasted_name(["pasted-text.txt", "pasted-text-3.txt"].into_iter()),
            "pasted-text-2.txt"
        );
    }

    #[test]
    fn literal_paste_requires_only_the_platform_paste_modifiers_and_shift() {
        let key = if cfg!(target_os = "macos") {
            "cmd-shift-v"
        } else {
            "ctrl-shift-v"
        };
        assert!(paste_as_text_key(&Keystroke::parse(key).unwrap()));
        for key in ["ctrl-v", "cmd-v", "ctrl-shift-alt-v", "cmd-shift-alt-v", "shift-v"] {
            assert!(!paste_as_text_key(&Keystroke::parse(key).unwrap()));
        }
    }
}
