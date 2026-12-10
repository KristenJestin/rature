//! GPUI's pointer, wheel and key events as Blitz's.

use blitz_traits::SmolStr;
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent,
    BlitzWheelPhase, BlitzWheelSource, KeyState, MouseEventButton, MouseEventButtons,
    PointerCoords, PointerDetails,
};
use keyboard_types::{Code, Key, Location, Modifiers as KeyMods, NamedKey};

/// Where the pointer is, in the page's CSS pixels, from the top left of the element showing it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct At {
    pub x: f32,
    pub y: f32,
}

pub fn modifiers(m: &gpui::Modifiers) -> KeyMods {
    let mut mods = KeyMods::empty();
    mods.set(KeyMods::CONTROL, m.control);
    mods.set(KeyMods::ALT, m.alt);
    mods.set(KeyMods::SHIFT, m.shift);
    mods.set(KeyMods::META, m.platform);
    mods
}

pub fn button(button: gpui::MouseButton) -> MouseEventButton {
    match button {
        gpui::MouseButton::Left => MouseEventButton::Main,
        gpui::MouseButton::Right => MouseEventButton::Secondary,
        gpui::MouseButton::Middle => MouseEventButton::Auxiliary,
        gpui::MouseButton::Navigate(gpui::NavigationDirection::Back) => MouseEventButton::Fourth,
        gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward) => MouseEventButton::Fifth,
    }
}

fn coords(at: At, scroll: (f32, f32)) -> PointerCoords {
    PointerCoords {
        screen_x: at.x,
        screen_y: at.y,
        client_x: at.x,
        client_y: at.y,
        page_x: at.x + scroll.0,
        page_y: at.y + scroll.1,
    }
}

/// The mouse as a pointer: a move, a press or a release.
pub fn pointer(
    at: At,
    scroll: (f32, f32),
    button: MouseEventButton,
    buttons: MouseEventButtons,
    mods: KeyMods,
) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::mouse(),
        is_primary: true,
        coords: coords(at, scroll),
        button,
        buttons,
        mods,
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

/// A wheel's turn: `lines` from a wheel, else pixels from a touchpad, in the page's CSS pixels.
/// GPUI and Blitz agree on its sign: positive scrolls up.
pub fn wheel(
    at: At,
    scroll: (f32, f32),
    delta: gpui::ScrollDelta,
    zoom: f32,
    buttons: MouseEventButtons,
    mods: KeyMods,
) -> BlitzWheelEvent {
    let (delta, source) = match delta {
        gpui::ScrollDelta::Lines(lines) => (
            BlitzWheelDelta::Lines(f64::from(lines.x), f64::from(lines.y)),
            BlitzWheelSource::Wheel,
        ),
        gpui::ScrollDelta::Pixels(pixels) => (
            BlitzWheelDelta::Pixels(
                f64::from(f32::from(pixels.x) * zoom),
                f64::from(f32::from(pixels.y) * zoom),
            ),
            BlitzWheelSource::Finger,
        ),
    };
    BlitzWheelEvent {
        delta,
        phase: BlitzWheelPhase::Moved,
        source,
        coords: coords(at, scroll),
        buttons,
        mods,
        element: Default::default(),
    }
}

/// A key pressed or let go. A key that types text carries it; one held with Ctrl or Super is a
/// shortcut and types nothing.
pub fn key(keystroke: &gpui::Keystroke, pressed: bool, repeat: bool) -> BlitzKeyEvent {
    let m = &keystroke.modifiers;
    let named = match keystroke.key.as_str() {
        "enter" => Some(NamedKey::Enter),
        "tab" => Some(NamedKey::Tab),
        "backspace" => Some(NamedKey::Backspace),
        "escape" => Some(NamedKey::Escape),
        "delete" => Some(NamedKey::Delete),
        "insert" => Some(NamedKey::Insert),
        "left" => Some(NamedKey::ArrowLeft),
        "right" => Some(NamedKey::ArrowRight),
        "up" => Some(NamedKey::ArrowUp),
        "down" => Some(NamedKey::ArrowDown),
        "home" => Some(NamedKey::Home),
        "end" => Some(NamedKey::End),
        "pageup" => Some(NamedKey::PageUp),
        "pagedown" => Some(NamedKey::PageDown),
        "shift" => Some(NamedKey::Shift),
        "control" => Some(NamedKey::Control),
        "alt" => Some(NamedKey::Alt),
        "platform" => Some(NamedKey::Meta),
        _ => None,
    };
    let shortcut = m.control || m.platform;
    let (key, text) = match named {
        Some(named) => (Key::Named(named), None),
        None => {
            let typed = keystroke
                .key_char
                .clone()
                .or_else(|| match keystroke.key.as_str() {
                    "space" => Some(" ".to_string()),
                    k if k.chars().count() == 1 && m.shift => Some(k.to_uppercase()),
                    k if k.chars().count() == 1 => Some(k.to_string()),
                    _ => None,
                });
            match typed {
                Some(typed) => {
                    let text = (!shortcut).then(|| SmolStr::new(&typed));
                    (Key::Character(typed), text)
                }
                None => (Key::Named(NamedKey::Unidentified), None),
            }
        }
    };
    BlitzKeyEvent {
        key,
        code: Code::Unidentified,
        modifiers: modifiers(m),
        location: Location::Standard,
        is_auto_repeating: repeat,
        is_composing: false,
        state: if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        },
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(key: &str, key_char: Option<&str>, m: gpui::Modifiers) -> gpui::Keystroke {
        gpui::Keystroke {
            modifiers: m,
            key: key.into(),
            key_char: key_char.map(Into::into),
        }
    }

    #[test]
    fn a_typed_letter_carries_its_text_and_a_shortcut_does_not() {
        let typed = key(&stroke("a", Some("a"), Default::default()), true, false);
        assert_eq!(typed.key, Key::Character("a".into()));
        assert_eq!(typed.text.as_deref(), Some("a"));
        let ctrl = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let shortcut = key(&stroke("a", None, ctrl), true, false);
        assert_eq!(shortcut.key, Key::Character("a".into()));
        assert_eq!(shortcut.text, None);
        assert!(shortcut.modifiers.contains(KeyMods::CONTROL));
        let enter = key(&stroke("enter", None, Default::default()), true, false);
        assert_eq!(enter.key, Key::Named(NamedKey::Enter));
    }
}
