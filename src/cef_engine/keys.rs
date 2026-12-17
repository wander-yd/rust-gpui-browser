//! Translating CEF key events. CEF reports Windows virtual-key codes on every platform.

use crate::engine::{Shortcut, StrayKey};

pub const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
pub const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
pub const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;
pub const EVENTFLAG_COMMAND_DOWN: u32 = 1 << 7;

const VK_L: i32 = 0x4C;
const VK_R: i32 = 0x52;
const VK_T: i32 = 0x54;
const VK_W: i32 = 0x57;
const VK_F5: i32 = 0x74;

/// The browser-level shortcut a key-down stands for, if any.
pub fn shortcut_for(modifiers: u32, key_code: i32) -> Option<Shortcut> {
    let modifiers =
        modifiers & (EVENTFLAG_SHIFT_DOWN | EVENTFLAG_CONTROL_DOWN | EVENTFLAG_ALT_DOWN);
    match (modifiers, key_code) {
        (EVENTFLAG_CONTROL_DOWN, VK_T) => Some(Shortcut::NewTab),
        (EVENTFLAG_CONTROL_DOWN, VK_W) => Some(Shortcut::CloseTab),
        (EVENTFLAG_CONTROL_DOWN, VK_L) => Some(Shortcut::FocusAddressBar),
        (EVENTFLAG_CONTROL_DOWN, VK_R) | (0, VK_F5) => Some(Shortcut::Reload),
        _ => None,
    }
}

/// Describes a key-down for the shell. `character` is the UTF-16 unit the key would type.
pub fn stray_key(modifiers: u32, key_code: i32, character: u16) -> Option<StrayKey> {
    let typed = char::from_u32(character as u32).filter(|c| !c.is_control());
    let key = match key_code {
        0x08 => "backspace".to_string(),
        0x09 => "tab".to_string(),
        0x0D => "enter".to_string(),
        0x1B => "escape".to_string(),
        0x20 => "space".to_string(),
        0x21 => "pageup".to_string(),
        0x22 => "pagedown".to_string(),
        0x23 => "end".to_string(),
        0x24 => "home".to_string(),
        0x25 => "left".to_string(),
        0x26 => "up".to_string(),
        0x27 => "right".to_string(),
        0x28 => "down".to_string(),
        0x2E => "delete".to_string(),
        0x30..=0x39 | 0x41..=0x5A => ((key_code as u8) as char).to_ascii_lowercase().to_string(),
        0x70..=0x7B => format!("f{}", key_code - 0x6F),
        // Modifier keys on their own are not keystrokes.
        0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 => return None,
        _ => typed?.to_lowercase().to_string(),
    };
    let control = modifiers & EVENTFLAG_CONTROL_DOWN != 0;
    let alt = modifiers & EVENTFLAG_ALT_DOWN != 0;
    let meta = modifiers & EVENTFLAG_COMMAND_DOWN != 0;
    Some(StrayKey {
        key,
        // With Ctrl/Alt/Meta held the key is a command, not text.
        text: typed
            .filter(|_| !(control || alt || meta))
            .map(String::from),
        control,
        alt,
        shift: modifiers & EVENTFLAG_SHIFT_DOWN != 0,
        meta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_need_exactly_ctrl() {
        assert_eq!(
            shortcut_for(EVENTFLAG_CONTROL_DOWN, VK_T),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            shortcut_for(EVENTFLAG_CONTROL_DOWN | EVENTFLAG_SHIFT_DOWN, VK_T),
            None
        );
        assert_eq!(shortcut_for(0, VK_T), None);
        assert_eq!(shortcut_for(0, VK_F5), Some(Shortcut::Reload));
    }

    #[test]
    fn letters_carry_the_typed_text() {
        let key = stray_key(EVENTFLAG_SHIFT_DOWN, 0x41, 'A' as u16).unwrap();
        assert_eq!(
            (key.key.as_str(), key.text.as_deref(), key.shift),
            ("a", Some("A"), true)
        );
    }

    #[test]
    fn commands_carry_no_text() {
        let key = stray_key(EVENTFLAG_CONTROL_DOWN, 0x41, 'a' as u16).unwrap();
        assert_eq!((key.key.as_str(), key.text, key.control), ("a", None, true));
        let key = stray_key(0, 0x0D, '\r' as u16).unwrap();
        assert_eq!((key.key.as_str(), key.text), ("enter", None));
        let key = stray_key(0, 0x25, 0).unwrap();
        assert_eq!(key.key, "left");
    }

    #[test]
    fn punctuation_uses_the_typed_character() {
        let key = stray_key(0, 0xBE, '.' as u16).unwrap();
        assert_eq!((key.key.as_str(), key.text.as_deref()), (".", Some(".")));
    }

    #[test]
    fn lone_modifiers_are_ignored() {
        assert_eq!(stray_key(EVENTFLAG_SHIFT_DOWN, 0x10, 0), None);
    }
}
