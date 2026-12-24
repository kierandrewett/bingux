//! Keys as a compositor names them: X keysym names and the text the keymap made.

use freya::prelude::{Code, Key, NamedKey};

/// The Freya key for a keysym (`"Return"`, `"Left"`, `"a"`) and the text it produced.
///
/// A key that makes printable text is that text, as winit reports it. A chord with Ctrl makes a
/// control character, not text, so a single-character keysym names it (`ctrl+z` is `"z"`), and so
/// does a key whose text is empty. Anything else that has a name is a named key.
pub(crate) fn map_key(keysym: &str, text: &str) -> Key {
    if let Some(named) = named_key(keysym) {
        return named;
    }
    if !text.is_empty() && !text.chars().any(char::is_control) {
        return Key::Character(text.to_string());
    }
    if let Some(character) = punctuation(keysym) {
        return Key::Character(character.to_string());
    }
    let mut chars = keysym.chars();
    match (chars.next(), chars.next()) {
        (Some(only), None) => Key::Character(only.to_string()),
        _ => Key::Named(NamedKey::Unidentified),
    }
}

/// Whether the key is only ever typed with Shift held, whatever modifiers the host says are held. A keymap names Shift+Tab
/// `ISO_Left_Tab` (a layout has no other key for it), and a host that tracks modifiers from the keys it hears never hears
/// Shift when the compositor applies it without a key event of its own (a chord from a virtual keyboard, a modifier the
/// compositor latched), so the keysym is all that says Shift is down. GTK and Qt read it the same way.
pub(crate) fn implies_shift(keysym: &str) -> bool {
    keysym == "ISO_Left_Tab"
}

/// The key a physical key name of the W3C list (`"KeyC"`, `"Digit1"`) stands for, or none.
pub(crate) fn map_code(code: Option<&str>) -> Code {
    code.and_then(|name| name.parse::<Code>().ok())
        .unwrap_or(Code::Unidentified)
}

fn punctuation(keysym: &str) -> Option<&'static str> {
    Some(match keysym {
        "space" => " ",
        "plus" => "+",
        "minus" => "-",
        "equal" => "=",
        "underscore" => "_",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "colon" => ":",
        "apostrophe" => "'",
        "quotedbl" => "\"",
        "grave" => "`",
        "asciitilde" => "~",
        "bracketleft" => "[",
        "bracketright" => "]",
        "braceleft" => "{",
        "braceright" => "}",
        "parenleft" => "(",
        "parenright" => ")",
        "less" => "<",
        "greater" => ">",
        "question" => "?",
        "exclam" => "!",
        "at" => "@",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "asciicircum" => "^",
        "ampersand" => "&",
        "asterisk" => "*",
        "bar" => "|",
        _ => return None,
    })
}

fn named_key(keysym: &str) -> Option<Key> {
    let named = match keysym {
        "Return" | "KP_Enter" | "ISO_Enter" => NamedKey::Enter,
        "BackSpace" => NamedKey::Backspace,
        "Tab" | "ISO_Left_Tab" | "KP_Tab" => NamedKey::Tab,
        "Escape" => NamedKey::Escape,
        "Delete" | "KP_Delete" => NamedKey::Delete,
        "Insert" | "KP_Insert" => NamedKey::Insert,
        "Left" | "KP_Left" => NamedKey::ArrowLeft,
        "Right" | "KP_Right" => NamedKey::ArrowRight,
        "Up" | "KP_Up" => NamedKey::ArrowUp,
        "Down" | "KP_Down" => NamedKey::ArrowDown,
        "Home" | "KP_Home" => NamedKey::Home,
        "End" | "KP_End" => NamedKey::End,
        "Page_Up" | "Prior" | "KP_Page_Up" => NamedKey::PageUp,
        "Page_Down" | "Next" | "KP_Page_Down" => NamedKey::PageDown,
        "Menu" => NamedKey::ContextMenu,
        "Pause" => NamedKey::Pause,
        "Print" => NamedKey::PrintScreen,
        "Shift_L" | "Shift_R" => NamedKey::Shift,
        "Control_L" | "Control_R" => NamedKey::Control,
        "Alt_L" | "Alt_R" => NamedKey::Alt,
        "ISO_Level3_Shift" => NamedKey::AltGraph,
        "Super_L" | "Super_R" | "Meta_L" | "Meta_R" | "Hyper_L" | "Hyper_R" => NamedKey::Meta,
        "Caps_Lock" => NamedKey::CapsLock,
        "Num_Lock" => NamedKey::NumLock,
        "Scroll_Lock" => NamedKey::ScrollLock,
        "F1" => NamedKey::F1,
        "F2" => NamedKey::F2,
        "F3" => NamedKey::F3,
        "F4" => NamedKey::F4,
        "F5" => NamedKey::F5,
        "F6" => NamedKey::F6,
        "F7" => NamedKey::F7,
        "F8" => NamedKey::F8,
        "F9" => NamedKey::F9,
        "F10" => NamedKey::F10,
        "F11" => NamedKey::F11,
        "F12" => NamedKey::F12,
        "F13" => NamedKey::F13,
        "F14" => NamedKey::F14,
        "F15" => NamedKey::F15,
        "F16" => NamedKey::F16,
        "F17" => NamedKey::F17,
        "F18" => NamedKey::F18,
        "F19" => NamedKey::F19,
        "F20" => NamedKey::F20,
        "F21" => NamedKey::F21,
        "F22" => NamedKey::F22,
        "F23" => NamedKey::F23,
        "F24" => NamedKey::F24,
        "XF86AudioRaiseVolume" => NamedKey::AudioVolumeUp,
        "XF86AudioLowerVolume" => NamedKey::AudioVolumeDown,
        "XF86AudioMute" => NamedKey::AudioVolumeMute,
        "XF86AudioPlay" => NamedKey::MediaPlayPause,
        "XF86AudioStop" => NamedKey::MediaStop,
        "XF86AudioNext" => NamedKey::MediaTrackNext,
        "XF86AudioPrev" => NamedKey::MediaTrackPrevious,
        "XF86MonBrightnessUp" => NamedKey::BrightnessUp,
        "XF86MonBrightnessDown" => NamedKey::BrightnessDown,
        _ => return None,
    };
    Some(Key::Named(named))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_keymaps_name_for_shift_tab_implies_shift() {
        assert!(implies_shift("ISO_Left_Tab"));
        assert!(!implies_shift("Tab") && !implies_shift("KP_Tab") && !implies_shift("a"));
    }

    #[test]
    fn named_keys_follow_their_keysym() {
        assert_eq!(map_key("Return", "\r"), Key::Named(NamedKey::Enter));
        assert_eq!(
            map_key("BackSpace", "\u{8}"),
            Key::Named(NamedKey::Backspace)
        );
        assert_eq!(map_key("ISO_Left_Tab", ""), Key::Named(NamedKey::Tab));
        assert_eq!(map_key("Page_Down", ""), Key::Named(NamedKey::PageDown));
        assert_eq!(map_key("F5", ""), Key::Named(NamedKey::F5));
    }

    #[test]
    fn printable_text_is_the_key_and_a_control_chord_names_the_key_by_its_keysym() {
        assert_eq!(map_key("a", "a"), Key::Character("a".into()));
        assert_eq!(map_key("A", "A"), Key::Character("A".into()));
        assert_eq!(map_key("eacute", "é"), Key::Character("é".into()));
        // Ctrl+Z: the keymap's text is the control character, the keysym is "z".
        assert_eq!(map_key("z", "\u{1a}"), Key::Character("z".into()));
        assert_eq!(map_key("space", " "), Key::Character(" ".into()));
        assert_eq!(map_key("plus", ""), Key::Character("+".into()));
        assert_eq!(
            map_key("XF86Unheard", ""),
            Key::Named(NamedKey::Unidentified)
        );
    }

    #[test]
    fn a_physical_key_name_maps_to_its_code() {
        assert_eq!(map_code(Some("KeyC")), Code::KeyC);
        assert_eq!(map_code(Some("nonsense")), Code::Unidentified);
        assert_eq!(map_code(None), Code::Unidentified);
    }
}
