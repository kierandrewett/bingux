//! Reading the arguments of an export.
//!
//! `gnoblinctl plugin call` types each argument it is given as a bare value (`true`, `false`, a whole number, a decimal number, else
//! text) and does not read quotes, so a text that looks like one of those (a search for `2024`, a request named `42`) reaches the
//! export as a number or a flag. An export that takes text reads it with [`text`].

use gnoblin::services::Val;

/// The argument at `at` as text: a text as it is, a number or a flag as the characters it was typed with. A missing argument and a
/// kind that is no scalar are `None`.
///
/// A decimal number comes back as `f64` prints it, so `1.50` reads as `1.5`: an export that must keep such a text takes it in a JSON
/// document, which is text.
pub fn text(args: &[Val], at: usize) -> Option<String> {
    match args.get(at)? {
        Val::Text(text) => Some(text.clone()),
        Val::Int(number) => Some(number.to_string()),
        Val::Uint(number) => Some(number.to_string()),
        Val::Double(number) => Some(number.to_string()),
        Val::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// [`text`], with `""` for what is not there.
pub fn text_or_empty(args: &[Val], at: usize) -> String {
    text(args, at).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_was_typed_as_a_number_or_a_flag_reads_back_as_the_characters() {
        let args = [
            Val::Text("mail".into()),
            Val::Int(2024),
            Val::Uint(7),
            Val::Double(0.5),
            Val::Bool(true),
            Val::Int(-5),
        ];
        let read: Vec<String> = (0..args.len()).map(|at| text_or_empty(&args, at)).collect();
        assert_eq!(read, ["mail", "2024", "7", "0.5", "true", "-5"]);
    }

    #[test]
    fn nothing_there_is_none_and_empty() {
        assert_eq!(text(&[], 0), None);
        assert_eq!(text_or_empty(&[], 3), "");
    }
}
