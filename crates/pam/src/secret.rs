//! A typed secret: one buffer that is overwritten when it is emptied, sent or dropped, and that never prints.

use zeroize::{Zeroize, Zeroizing};

/// The most a secret holds, in bytes. A longer entry is cut at a character boundary: no password check wants more.
pub const MOST: usize = 1024;

/// What a person typed as a secret.
///
/// It has no `Debug`, `Display`, `Clone` or `Serialize`: the only ways out are [`Secret::into_bytes`], which moves the buffer
/// to its one reader, and [`Secret::dots`], the number of characters. Every way the buffer ends wipes it.
#[derive(Default)]
pub struct Secret {
    bytes: Zeroizing<Vec<u8>>,
}

impl Secret {
    /// An empty secret.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds typed text, minus control characters. Text that would pass [`MOST`] bytes is dropped whole, character by
    /// character, so the buffer never grows (and never reallocates, which would leave a copy behind).
    pub fn push_str(&mut self, text: &str) {
        for character in text.chars().filter(|character| !character.is_control()) {
            let mut utf8 = [0u8; 4];
            let encoded = character.encode_utf8(&mut utf8);
            if self.bytes.len() + encoded.len() > MOST {
                utf8.zeroize();
                break;
            }
            self.bytes.extend_from_slice(encoded.as_bytes());
            utf8.zeroize();
        }
    }

    /// Takes the last character away, overwriting it.
    pub fn pop(&mut self) {
        let Some(start) = (0..self.bytes.len())
            .rev()
            .find(|at| self.bytes[*at] & 0xC0 != 0x80)
        else {
            return;
        };
        self.bytes[start..].zeroize();
        self.bytes.truncate(start);
    }

    /// Overwrites and empties the buffer. The capacity stays, so the next entry does not allocate.
    pub fn wipe(&mut self) {
        self.bytes.zeroize();
    }

    /// How many characters there are: how many dots to draw.
    pub fn dots(&self) -> usize {
        self.bytes
            .iter()
            .filter(|byte| **byte & 0xC0 != 0x80)
            .count()
    }

    /// Whether nothing is typed.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The text, for a field that shows what is typed (a prompt with echo on). The caller must not keep it.
    pub fn visible(&self) -> &str {
        std::str::from_utf8(&self.bytes).unwrap_or("")
    }

    /// Moves the bytes out for sending. What is left behind is empty; the returned buffer wipes itself when dropped.
    pub fn into_bytes(&mut self) -> Zeroizing<Vec<u8>> {
        std::mem::take(&mut self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_count_characters_not_bytes() {
        let mut secret = Secret::new();
        secret.push_str("aé😀");
        assert_eq!(secret.dots(), 3);
        secret.pop();
        assert_eq!(secret.dots(), 2);
        assert_eq!(secret.visible(), "aé");
    }

    #[test]
    fn control_characters_never_enter() {
        let mut secret = Secret::new();
        secret.push_str("a\n\t\u{7f}b\r");
        assert_eq!(secret.visible(), "ab");
    }

    #[test]
    fn the_buffer_stops_at_the_limit_on_a_character_boundary() {
        let mut secret = Secret::new();
        secret.push_str(&"é".repeat(MOST));
        assert_eq!(secret.bytes.len(), MOST);
        assert_eq!(secret.dots(), MOST / 2);
    }

    #[test]
    fn wiping_zeroes_the_bytes_in_place() {
        let mut secret = Secret::new();
        secret.push_str("hunter2");
        let at = secret.bytes.as_ptr();
        let held = secret.bytes.len();
        secret.wipe();
        assert!(secret.is_empty());
        // SAFETY: the capacity of the vector is still allocated and its first `held` bytes were initialised before the wipe.
        let after = unsafe { std::slice::from_raw_parts(at, held) };
        assert!(
            after.iter().all(|byte| *byte == 0),
            "the bytes were overwritten"
        );
    }

    #[test]
    fn taking_the_bytes_leaves_nothing_behind() {
        let mut secret = Secret::new();
        secret.push_str("hunter2");
        let taken = secret.into_bytes();
        assert_eq!(taken.as_slice(), b"hunter2");
        assert!(secret.is_empty());
        assert_eq!(secret.dots(), 0);
    }

    #[test]
    fn popping_an_empty_secret_does_nothing() {
        let mut secret = Secret::new();
        secret.pop();
        assert!(secret.is_empty());
    }
}
