//! What a key does in a terminal: the bytes a program reads, or a command of the view itself.
//!
//! The table is xterm's, which is what `TERM=xterm-256color` promises: arrows, Home and End move to the `SS3` forms while
//! the program has asked for application cursor keys, a modifier becomes the `1;m` parameter of the `CSI` form, Alt
//! prefixes `ESC`, and Control maps a letter to its control byte. The view's own commands are Ctrl+Shift+C and
//! Ctrl+Shift+V (`SidebarTerminal.qml:74-83`), and Shift with the paging keys to scroll the history.

use freya::prelude::{Key, Modifiers, NamedKey};
use rio_vt::crosswords::Mode;

/// How far a key scrolls the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scrolling {
    Lines(i32),
    Pages(i32),
    Top,
    Bottom,
}

/// What a key press asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyAction {
    /// Bytes for the program.
    Send(Vec<u8>),
    /// A scroll of the history, which the program never hears of.
    Scroll(Scrolling),
    /// Copy the selection (Ctrl+Shift+C).
    Copy,
    /// Paste the clipboard (Ctrl+Shift+V).
    Paste,
}

/// The xterm modifier parameter: `1 + shift + 2 alt + 4 ctrl`.
fn parameter(modifiers: Modifiers) -> u8 {
    1 + u8::from(modifiers.contains(Modifiers::SHIFT))
        + 2 * u8::from(modifiers.contains(Modifiers::ALT))
        + 4 * u8::from(modifiers.contains(Modifiers::CONTROL))
}

/// `ESC [ final`, or `ESC [ 1 ; m final` under a modifier.
fn csi(modifiers: Modifiers, last: char) -> Vec<u8> {
    match parameter(modifiers) {
        1 => format!("\x1b[{last}").into_bytes(),
        m => format!("\x1b[1;{m}{last}").into_bytes(),
    }
}

/// `ESC O final` (application cursor keys and F1 to F4), or the `CSI` form under a modifier.
fn ss3(modifiers: Modifiers, last: char) -> Vec<u8> {
    match parameter(modifiers) {
        1 => format!("\x1bO{last}").into_bytes(),
        m => format!("\x1b[1;{m}{last}").into_bytes(),
    }
}

/// `ESC [ number ~`, with the modifier parameter after it.
fn tilde(modifiers: Modifiers, number: u8) -> Vec<u8> {
    match parameter(modifiers) {
        1 => format!("\x1b[{number}~").into_bytes(),
        m => format!("\x1b[{number};{m}~").into_bytes(),
    }
}

/// The control byte of an ASCII character: `a` and `A` give 1, `[` gives 27, `?` gives 127, space and `@` give 0.
fn control_byte(character: char) -> Option<u8> {
    match character {
        'a'..='z' => Some(character as u8 - b'a' + 1),
        'A'..='Z' => Some(character as u8 - b'A' + 1),
        ' ' | '@' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

/// The one character of `text`, if it is only one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

/// What `key` held with `modifiers` does while the program is in `mode`; `None` is a key the terminal does not use, which
/// goes on to whatever is listening above it.
pub(crate) fn key_action(key: &Key, modifiers: Modifiers, mode: Mode) -> Option<KeyAction> {
    // A command key of the desktop is never the program's.
    if modifiers.contains(Modifiers::META) {
        return None;
    }
    let shift = modifiers.contains(Modifiers::SHIFT);
    let ctrl = modifiers.contains(Modifiers::CONTROL);
    let alt = modifiers.contains(Modifiers::ALT);
    let application = mode.contains(Mode::APP_CURSOR);
    let history = !mode.contains(Mode::ALT_SCREEN);
    let escaped = |mut bytes: Vec<u8>| {
        if alt {
            bytes.insert(0, 0x1b);
        }
        KeyAction::Send(bytes)
    };
    match key {
        Key::Character(text) => {
            let single = single_char(text);
            if ctrl && shift && !alt {
                match single.map(|letter| letter.to_ascii_lowercase()) {
                    Some('c') => return Some(KeyAction::Copy),
                    Some('v') => return Some(KeyAction::Paste),
                    _ => {}
                }
            }
            if ctrl && let Some(byte) = single.and_then(control_byte) {
                return Some(escaped(vec![byte]));
            }
            Some(escaped(text.as_bytes().to_vec()))
        }
        Key::Named(named) => match named {
            NamedKey::Enter => Some(escaped(b"\r".to_vec())),
            NamedKey::Tab if shift => Some(KeyAction::Send(b"\x1b[Z".to_vec())),
            NamedKey::Tab => Some(escaped(b"\t".to_vec())),
            NamedKey::Escape => Some(escaped(vec![0x1b])),
            NamedKey::Backspace if ctrl => Some(escaped(vec![0x08])),
            NamedKey::Backspace => Some(escaped(vec![0x7f])),
            NamedKey::Delete => Some(KeyAction::Send(tilde(modifiers, 3))),
            NamedKey::Insert => Some(KeyAction::Send(tilde(modifiers, 2))),
            NamedKey::ArrowUp
            | NamedKey::ArrowDown
            | NamedKey::ArrowLeft
            | NamedKey::ArrowRight => {
                let (last, lines) = match named {
                    NamedKey::ArrowUp => ('A', 1),
                    NamedKey::ArrowDown => ('B', -1),
                    NamedKey::ArrowRight => ('C', 0),
                    _ => ('D', 0),
                };
                if shift && !ctrl && !alt && history && lines != 0 {
                    return Some(KeyAction::Scroll(Scrolling::Lines(lines)));
                }
                Some(KeyAction::Send(if application {
                    ss3(modifiers, last)
                } else {
                    csi(modifiers, last)
                }))
            }
            NamedKey::Home | NamedKey::End => {
                let top = *named == NamedKey::Home;
                if shift && !ctrl && !alt && history {
                    return Some(KeyAction::Scroll(if top {
                        Scrolling::Top
                    } else {
                        Scrolling::Bottom
                    }));
                }
                let last = if top { 'H' } else { 'F' };
                Some(KeyAction::Send(if application {
                    ss3(modifiers, last)
                } else {
                    csi(modifiers, last)
                }))
            }
            NamedKey::PageUp | NamedKey::PageDown => {
                let up = *named == NamedKey::PageUp;
                if shift && !ctrl && !alt && history {
                    return Some(KeyAction::Scroll(Scrolling::Pages(if up { 1 } else { -1 })));
                }
                Some(KeyAction::Send(tilde(modifiers, if up { 5 } else { 6 })))
            }
            NamedKey::F1 => Some(KeyAction::Send(ss3(modifiers, 'P'))),
            NamedKey::F2 => Some(KeyAction::Send(ss3(modifiers, 'Q'))),
            NamedKey::F3 => Some(KeyAction::Send(ss3(modifiers, 'R'))),
            NamedKey::F4 => Some(KeyAction::Send(ss3(modifiers, 'S'))),
            NamedKey::F5 => Some(KeyAction::Send(tilde(modifiers, 15))),
            NamedKey::F6 => Some(KeyAction::Send(tilde(modifiers, 17))),
            NamedKey::F7 => Some(KeyAction::Send(tilde(modifiers, 18))),
            NamedKey::F8 => Some(KeyAction::Send(tilde(modifiers, 19))),
            NamedKey::F9 => Some(KeyAction::Send(tilde(modifiers, 20))),
            NamedKey::F10 => Some(KeyAction::Send(tilde(modifiers, 21))),
            NamedKey::F11 => Some(KeyAction::Send(tilde(modifiers, 23))),
            NamedKey::F12 => Some(KeyAction::Send(tilde(modifiers, 24))),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(key: Key, modifiers: Modifiers, mode: Mode) -> Vec<u8> {
        match key_action(&key, modifiers, mode) {
            Some(KeyAction::Send(bytes)) => bytes,
            other => panic!("expected bytes for {key:?}, got {other:?}"),
        }
    }

    fn plain(key: Key) -> Vec<u8> {
        send(key, Modifiers::empty(), Mode::NONE)
    }

    #[test]
    fn text_is_sent_as_typed_and_alt_prefixes_escape() {
        assert_eq!(plain(Key::Character("a".into())), b"a");
        assert_eq!(plain(Key::Character("é".into())), "é".as_bytes());
        assert_eq!(
            send(Key::Character("b".into()), Modifiers::ALT, Mode::NONE),
            b"\x1bb"
        );
    }

    #[test]
    fn control_maps_a_character_to_its_control_byte() {
        let ctrl = |text: &str| send(Key::Character(text.into()), Modifiers::CONTROL, Mode::NONE);
        assert_eq!(ctrl("c"), [3]);
        assert_eq!(ctrl("C"), [3]);
        assert_eq!(ctrl("d"), [4]);
        assert_eq!(ctrl(" "), [0]);
        assert_eq!(ctrl("["), [0x1b]);
        assert_eq!(ctrl("\\"), [0x1c]);
        assert_eq!(ctrl("?"), [0x7f]);
        assert_eq!(ctrl("_"), [0x1f]);
        assert_eq!(
            send(
                Key::Character("a".into()),
                Modifiers::CONTROL | Modifiers::ALT,
                Mode::NONE
            ),
            [0x1b, 1]
        );
    }

    #[test]
    fn ctrl_shift_c_and_v_are_the_views_copy_and_paste() {
        let both = Modifiers::CONTROL | Modifiers::SHIFT;
        assert_eq!(
            key_action(&Key::Character("C".into()), both, Mode::NONE),
            Some(KeyAction::Copy)
        );
        assert_eq!(
            key_action(&Key::Character("V".into()), both, Mode::NONE),
            Some(KeyAction::Paste)
        );
        // Plain Ctrl+C is the interrupt.
        assert_eq!(
            send(Key::Character("c".into()), Modifiers::CONTROL, Mode::NONE),
            [3]
        );
    }

    #[test]
    fn the_editing_keys_send_their_xterm_bytes() {
        assert_eq!(plain(Key::Named(NamedKey::Enter)), b"\r");
        assert_eq!(plain(Key::Named(NamedKey::Tab)), b"\t");
        assert_eq!(
            send(Key::Named(NamedKey::Tab), Modifiers::SHIFT, Mode::NONE),
            b"\x1b[Z"
        );
        assert_eq!(plain(Key::Named(NamedKey::Escape)), [0x1b]);
        assert_eq!(plain(Key::Named(NamedKey::Backspace)), [0x7f]);
        assert_eq!(plain(Key::Named(NamedKey::Delete)), b"\x1b[3~");
        assert_eq!(plain(Key::Named(NamedKey::Insert)), b"\x1b[2~");
        assert_eq!(plain(Key::Named(NamedKey::PageUp)), b"\x1b[5~");
        assert_eq!(plain(Key::Named(NamedKey::PageDown)), b"\x1b[6~");
    }

    #[test]
    fn arrows_follow_the_cursor_key_mode_and_carry_modifiers() {
        assert_eq!(plain(Key::Named(NamedKey::ArrowUp)), b"\x1b[A");
        assert_eq!(
            send(
                Key::Named(NamedKey::ArrowUp),
                Modifiers::empty(),
                Mode::APP_CURSOR
            ),
            b"\x1bOA"
        );
        assert_eq!(
            send(
                Key::Named(NamedKey::ArrowRight),
                Modifiers::CONTROL,
                Mode::NONE
            ),
            b"\x1b[1;5C"
        );
        assert_eq!(
            send(
                Key::Named(NamedKey::ArrowLeft),
                Modifiers::CONTROL | Modifiers::ALT,
                Mode::APP_CURSOR
            ),
            b"\x1b[1;7D"
        );
        assert_eq!(plain(Key::Named(NamedKey::Home)), b"\x1b[H");
        assert_eq!(
            send(
                Key::Named(NamedKey::End),
                Modifiers::empty(),
                Mode::APP_CURSOR
            ),
            b"\x1bOF"
        );
    }

    #[test]
    fn function_keys_use_ss3_then_tilde() {
        assert_eq!(plain(Key::Named(NamedKey::F1)), b"\x1bOP");
        assert_eq!(plain(Key::Named(NamedKey::F4)), b"\x1bOS");
        assert_eq!(plain(Key::Named(NamedKey::F5)), b"\x1b[15~");
        assert_eq!(plain(Key::Named(NamedKey::F12)), b"\x1b[24~");
        assert_eq!(
            send(Key::Named(NamedKey::F5), Modifiers::SHIFT, Mode::NONE),
            b"\x1b[15;2~"
        );
    }

    #[test]
    fn shift_with_the_paging_keys_scrolls_the_history_except_on_the_alternate_screen() {
        let shift = Modifiers::SHIFT;
        assert_eq!(
            key_action(&Key::Named(NamedKey::PageUp), shift, Mode::NONE),
            Some(KeyAction::Scroll(Scrolling::Pages(1)))
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::PageDown), shift, Mode::NONE),
            Some(KeyAction::Scroll(Scrolling::Pages(-1)))
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::ArrowUp), shift, Mode::NONE),
            Some(KeyAction::Scroll(Scrolling::Lines(1)))
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::Home), shift, Mode::NONE),
            Some(KeyAction::Scroll(Scrolling::Top))
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::End), shift, Mode::NONE),
            Some(KeyAction::Scroll(Scrolling::Bottom))
        );
        // A full-screen program has no history: the program gets the key.
        assert_eq!(
            send(Key::Named(NamedKey::PageUp), shift, Mode::ALT_SCREEN),
            b"\x1b[5;2~"
        );
    }

    #[test]
    fn keys_of_the_desktop_and_keys_the_terminal_does_not_use_are_left_alone() {
        assert_eq!(
            key_action(&Key::Character("t".into()), Modifiers::META, Mode::NONE),
            None
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::Shift), Modifiers::SHIFT, Mode::NONE),
            None
        );
        assert_eq!(
            key_action(&Key::Named(NamedKey::F20), Modifiers::empty(), Mode::NONE),
            None
        );
    }
}
