//! GPUI's keys as Servo takes them: the DOM's `key`, its modifiers.

use gpui::Keystroke;
use servo::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};

/// The DOM key GPUI's `keystroke` is: a named key (`Enter`, `ArrowLeft`), else the character it
/// typed, else the key's own name. `None` for a key Servo has no use for.
pub fn key(keystroke: &Keystroke) -> Option<Key> {
    let named = match keystroke.key.as_str() {
        "enter" => NamedKey::Enter,
        "tab" => NamedKey::Tab,
        "backspace" => NamedKey::Backspace,
        "delete" => NamedKey::Delete,
        "insert" => NamedKey::Insert,
        "escape" => NamedKey::Escape,
        "left" => NamedKey::ArrowLeft,
        "right" => NamedKey::ArrowRight,
        "up" => NamedKey::ArrowUp,
        "down" => NamedKey::ArrowDown,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        "pageup" => NamedKey::PageUp,
        "pagedown" => NamedKey::PageDown,
        "f1" => NamedKey::F1,
        "f2" => NamedKey::F2,
        "f3" => NamedKey::F3,
        "f4" => NamedKey::F4,
        "f5" => NamedKey::F5,
        "f6" => NamedKey::F6,
        "f7" => NamedKey::F7,
        "f8" => NamedKey::F8,
        "f9" => NamedKey::F9,
        "f10" => NamedKey::F10,
        "f11" => NamedKey::F11,
        "f12" => NamedKey::F12,
        "shift" => NamedKey::Shift,
        "control" => NamedKey::Control,
        "alt" => NamedKey::Alt,
        "platform" => NamedKey::Meta,
        "space" => return Some(Key::Character(" ".into())),
        _ => {
            if let Some(typed) = keystroke.key_char.as_ref().filter(|c| !c.is_empty()) {
                return Some(Key::Character(typed.clone()));
            }
            let mut chars = keystroke.key.chars();
            return match (chars.next(), chars.next()) {
                // One character: as typed, upper case with Shift.
                (Some(c), None) if keystroke.modifiers.shift => {
                    Some(Key::Character(c.to_uppercase().collect()))
                }
                (Some(c), None) => Some(Key::Character(c.to_string())),
                _ => None,
            };
        }
    };
    Some(Key::Named(named))
}

pub fn modifiers(keystroke: &Keystroke) -> Modifiers {
    let m = &keystroke.modifiers;
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::CONTROL, m.control);
    modifiers.set(Modifiers::ALT, m.alt);
    modifiers.set(Modifiers::SHIFT, m.shift);
    modifiers.set(Modifiers::META, m.platform);
    modifiers
}

/// The keyboard event Servo takes for `keystroke` pressed (`down`) or released.
pub fn event(keystroke: &Keystroke, down: bool, repeat: bool) -> Option<KeyboardEvent> {
    let key = key(keystroke)?;
    let state = if down { KeyState::Down } else { KeyState::Up };
    Some(KeyboardEvent::new_without_event(
        state,
        key,
        Code::Unidentified,
        Location::Standard,
        modifiers(keystroke),
        repeat,
        false,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keystroke as parsed, with no character typed: what `key` makes of the key alone.
    fn stroke(text: &str) -> Keystroke {
        let mut keystroke = Keystroke::parse(text).unwrap();
        keystroke.key_char = None;
        keystroke
    }

    #[test]
    fn named_keys_and_characters() {
        assert_eq!(key(&stroke("enter")), Some(Key::Named(NamedKey::Enter)));
        assert_eq!(key(&stroke("left")), Some(Key::Named(NamedKey::ArrowLeft)));
        assert_eq!(key(&stroke("space")), Some(Key::Character(" ".into())));
        assert_eq!(key(&stroke("a")), Some(Key::Character("a".into())));
        assert_eq!(key(&stroke("shift-a")), Some(Key::Character("A".into())));
        let mut typed = stroke("e");
        typed.key_char = Some("é".into());
        assert_eq!(key(&typed), Some(Key::Character("é".into())));
    }

    #[test]
    fn modifiers_follow() {
        let m = modifiers(&stroke("ctrl-shift-k"));
        assert!(m.contains(Modifiers::CONTROL | Modifiers::SHIFT));
        assert!(!m.contains(Modifiers::ALT));
    }
}
