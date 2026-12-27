//! Full-colour marks bundled beside the symbolic set (`icons.rs`): a third party's logo that is drawn as it is, never tinted.
//!
//! One lookup by name serves every caller: [`mark`] returns the SVG bytes of a bundled mark. The files live in `marks/`.

/// The SVG of the mark called `name`, or `None` when no such mark is bundled.
pub fn mark(name: &str) -> Option<&'static [u8]> {
    match name {
        // The web search engine's logo: the unmodified official SVG, bundled so opening search never fetches it.
        "duckduckgo" => Some(include_bytes!("../marks/duckduckgo.svg")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::mark;

    #[test]
    fn a_bundled_mark_is_an_svg_and_an_unknown_name_is_none() {
        let svg = mark("duckduckgo").expect("duckduckgo is bundled");
        assert!(svg.starts_with(b"<svg"));
        assert!(mark("no-such-mark").is_none());
    }
}
