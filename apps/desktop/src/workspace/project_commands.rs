//! A project command's own key (`command_for`). The lists and the rest of the rules are
//! `nexus_desktop_sessions::project_commands`, re-exported here.

use gpui_kit::Keystroke;
pub(crate) use nexus_desktop_sessions::project_commands::*;
use nexus_workbench::scripts::ProjectScript;

/// The command whose own key `keystroke` is, from the project's list (`script-keys.ts`'s `scriptFor`), with whether
/// that key has Alt. It matches the key's place, not what it types, so ⇧1 (`!`) and ⌥D (`∂`) still match.
/// `mac`: Mod is ⌘ and Ctrl is not held, else Ctrl and ⌘ is not held.
pub fn command_for<'a>(
    list: &'a [ProjectScript],
    keystroke: &Keystroke,
    mac: bool,
) -> Option<(&'a ProjectScript, bool)> {
    let modifiers = keystroke.modifiers;
    let mod_key = if mac {
        modifiers.platform && !modifiers.control
    } else {
        modifiers.control && !modifiers.platform
    };
    if !mod_key {
        return None;
    }
    let place = crate::key_bindings::key_like(keystroke).code?;
    list.iter().find_map(|script| {
        let (alt, shift, code) = parse_strict(script.shortcut.as_deref()?)?;
        (modifiers.alt == alt && modifiers.shift == shift && place == code).then_some((script, alt))
    })
}

#[cfg(test)]
mod tests {
    use super::command_for;
    use gpui_kit::{Keystroke, Modifiers};
    use nexus_workbench::scripts::ProjectScript;

    fn script(id: &str, shortcut: Option<&str>) -> ProjectScript {
        ProjectScript {
            id: id.into(),
            name: id.into(),
            command: format!("run {id}"),
            shortcut: shortcut.map(String::from),
        }
    }

    fn press(key: &str, platform: bool, control: bool, alt: bool, shift: bool) -> Keystroke {
        Keystroke {
            key: key.into(),
            key_char: None,
            modifiers: Modifiers {
                platform,
                control,
                alt,
                shift,
                function: false,
            },
        }
    }

    #[test]
    fn a_key_press_finds_its_command_as_the_nexus_app_does() {
        let list = [
            script("dev", Some("Mod+Alt+KeyD")),
            script("test", Some("Mod+Shift+KeyR")),
            script("build", Some("Mod+Alt+Shift+F5")),
            script("one", Some("Mod+Shift+Digit1")),
            script("none", None),
            script("bad", Some("Mod+KeyB")),
        ];
        let hit = |keystroke: Keystroke, mac: bool| command_for(&list, &keystroke, mac).map(|(s, _)| s.id.clone());
        assert_eq!(hit(press("d", true, false, true, false), true).as_deref(), Some("dev"));
        assert_eq!(
            hit(press("r", false, true, false, true), false).as_deref(),
            Some("test")
        );
        assert_eq!(
            hit(press("f5", true, false, true, true), true).as_deref(),
            Some("build")
        );
        // Extra Shift, the other platform's Mod, both Mods, or Mod alone: nothing.
        assert_eq!(hit(press("d", true, false, true, true), true), None);
        assert_eq!(hit(press("d", false, true, true, false), true), None);
        assert_eq!(hit(press("d", true, true, true, false), true), None);
        assert_eq!(hit(press("b", true, false, false, false), true), None);
        assert_eq!(hit(press("e", true, false, true, false), true), None);
    }
}
