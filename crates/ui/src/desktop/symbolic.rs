//! Symbolic icons by name: `SymbolicIcon.qml` and `BinguxIcons.qml`.
//!
//! The shell asks for an icon by the name of a file (`battery-level-50-charging-symbolic`):
//! the names come from services (a battery's, a notification's, a Bluetooth device's), so a
//! closed enum cannot hold them. Every file of the bundled set is here by name. Names that
//! other programs send (the on-screen display of gnome-settings-daemon, the icon names BlueZ
//! gives a device) go through the alias table first, as `BinguxIconAliases.js` does; a name that
//! is neither draws the generic executable glyph, where the QML falls through to the system
//! theme (which Bingux does not read: see "Portability" in `AGENTS.md`).
//!
//! The glyphs are tinted at draw time like every bingux-ui icon: one fill path, and a second
//! path with `fill-opacity` where a level icon dims its "off" part.

use std::collections::HashMap;
use std::sync::LazyLock;

use freya::prelude::*;

use super::paint;
use super::symbolic_set::SET;
use crate::style::*;
use crate::surface::use_tokens;

/// The icon names other programs send, and the file that stands for each
/// (`BinguxIconAliases.js`).
const ALIASES: &[(&str, &str)] = &[
    (
        "audio-volume-overamplified-symbolic",
        "audio-volume-high-symbolic",
    ),
    (
        "microphone-sensitivity-high-symbolic",
        "audio-input-microphone-symbolic",
    ),
    (
        "microphone-sensitivity-medium-symbolic",
        "audio-input-microphone-symbolic",
    ),
    (
        "microphone-sensitivity-low-symbolic",
        "audio-input-microphone-symbolic",
    ),
    (
        "microphone-sensitivity-muted-symbolic",
        "audio-input-microphone-muted-symbolic",
    ),
    ("keyboard-brightness-symbolic", "input-keyboard-symbolic"),
    (
        "microphone-disabled-symbolic",
        "audio-input-microphone-muted-symbolic",
    ),
    ("touchpad-enabled-symbolic", "input-touchpad-symbolic"),
    ("touchpad-disabled-symbolic", "input-touchpad-symbolic"),
    ("audio-headset-symbolic", "audio-headphones-symbolic"),
    ("tablet-symbolic", "input-tablet-symbolic"),
    ("camera-video-symbolic", "video-generic-symbolic"),
];

/// What an unknown name draws.
const FALLBACK: &str = "application-x-executable-symbolic";

/// Whether an icon is drawn with a line: its root element sets `fill="none"` and a `stroke`, so the tint goes to the stroke. The
/// glyphs of the set are single filled paths and are tinted by their fill.
fn is_line_icon(svg: &[u8]) -> bool {
    #[cfg(test)]
    tests::SCANS.with(|scans| scans.set(scans.get() + 1));
    let Ok(text) = std::str::from_utf8(svg) else {
        return false;
    };
    let Some(start) = text.find("<svg") else {
        return false;
    };
    let root = text[start..].split('>').next().unwrap_or_default();
    root.contains("fill=\"none\"") && root.contains(" stroke=\"")
}

/// A file of the set with what is read off it once: whether its line is tinted rather than its fill.
#[derive(Clone, Copy)]
struct Glyph {
    bytes: &'static [u8],
    line: bool,
}

static INDEX: LazyLock<HashMap<&'static str, Glyph>> = LazyLock::new(build_index);

/// Scans every file of the set once, for what a render needs to know of it. A render looks the answer up and never reads the SVG.
fn build_index() -> HashMap<&'static str, Glyph> {
    SET.iter()
        .map(|&(name, bytes)| {
            (
                name,
                Glyph {
                    bytes,
                    line: is_line_icon(bytes),
                },
            )
        })
        .collect()
}

fn index() -> &'static HashMap<&'static str, Glyph> {
    &INDEX
}

fn symbolic_glyph(name: &str) -> Option<Glyph> {
    let canonical = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map_or(name, |(_, target)| *target);
    index().get(canonical).copied()
}

/// The SVG of the icon `name` names, after the aliases, or `None` when the set has no such
/// file.
pub fn symbolic_bytes(name: &str) -> Option<&'static [u8]> {
    symbolic_glyph(name).map(|glyph| glyph.bytes)
}

/// Every name of the set, in file order: what a picker or a test walks.
pub fn symbolic_names() -> impl Iterator<Item = &'static str> {
    SET.iter().map(|(name, _)| *name)
}

/// Rasterises the icon `name` names, `edge` logical px square in `colour`, on a worker into the cache a [`SymbolicIcon`] of that
/// size and tint reads, so the first frame that draws it finds it there. Call it from a render, for the icons a surface draws
/// first; one that is cached or on its way costs nothing.
pub(crate) fn warm_symbolic(name: &str, edge: f32, colour: Color) {
    let bytes = symbolic_bytes(name)
        .or_else(|| symbolic_bytes(FALLBACK))
        .unwrap_or(&[]);
    warm_svg(
        ImageSource::from((bytes.as_ptr() as usize, bytes)),
        edge,
        colour,
    );
}

/// An icon of the set by name, drawn `IconSize::Control` (16 px) in the text colour until
/// told otherwise. An unknown name draws the executable glyph.
pub fn symbolic_icon(name: impl Into<String>) -> SymbolicIcon {
    SymbolicIcon {
        name: name.into(),
        size: IconSize::Control,
        paint: paint(DeskPaint::Text),
        colour: None,
        edge: None,
    }
}

/// See [`symbolic_icon`].
#[derive(Clone, PartialEq)]
pub struct SymbolicIcon {
    name: String,
    size: IconSize,
    paint: Paint,
    colour: Option<Color>,
    edge: Option<f32>,
}

impl SymbolicIcon {
    /// The side of the square: 12 (a chevron), 16, 18, 24 px (`SymbolicIcon.implicitSize`).
    pub fn size(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    /// The tint, as a token. The default is `Theme.text`.
    pub fn paint(mut self, paint: Paint) -> Self {
        self.paint = paint;
        self
    }

    /// The side of the square in logical pixels, when it is none of the steps: a launcher row's 20, 46 or 50 px glyph.
    pub fn edge(mut self, edge: f32) -> Self {
        self.edge = Some(edge);
        self
    }

    /// The tint as a resolved colour, for a component that computed its own ink.
    pub fn colour(mut self, colour: Color) -> Self {
        self.colour = Some(colour);
        self
    }
}

impl Component for SymbolicIcon {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let colour = self.colour.unwrap_or_else(|| self.paint.color(&tokens));
        let glyph = symbolic_glyph(&self.name)
            .or_else(|| symbolic_glyph(FALLBACK))
            .unwrap_or(Glyph {
                bytes: &[],
                line: false,
            });
        let bytes = glyph.bytes;
        let edge = self.edge.unwrap_or_else(|| self.size.px());
        let viewer = SvgViewer::new(ImageSource::from((bytes.as_ptr() as usize, bytes)))
            .width(Size::px(edge))
            .height(Size::px(edge));
        // A line icon (a stroke and no fill) is tinted by its line, a glyph by its fill.
        let viewer = if glyph.line {
            viewer.stroke(colour)
        } else {
            viewer.fill(colour)
        };
        crate::icons::off_thread(viewer, colour)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many SVGs this thread has scanned with [`is_line_icon`].
        pub(super) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A file is a line icon when its own root says so, whatever it is called: the capture tool's files are, and no other is.
    #[test]
    fn only_files_that_draw_a_line_without_a_fill_are_line_icons() {
        let mut lines: Vec<&str> = symbolic_names()
            .filter(|name| is_line_icon(symbolic_bytes(name).expect("a file of the set")))
            .collect();
        lines.sort_unstable();
        let mut capture: Vec<&str> = symbolic_names()
            .filter(|name| name.starts_with("capture-"))
            .collect();
        capture.sort_unstable();
        assert!(!capture.is_empty());
        assert_eq!(lines, capture);
        assert!(is_line_icon(
            br##"<?xml version="1.0"?><svg viewBox="0 0 8 8" fill="none" stroke="#fff"><path d="M0 0h8"/></svg>"##
        ));
        assert!(!is_line_icon(
            br##"<svg viewBox="0 0 8 8" fill="none"><path stroke="#fff" d="M0 0h8"/></svg>"##
        ));
        assert!(!is_line_icon(
            br#"<svg viewBox="0 0 8 8"><path d="M0 0h8v8z"/></svg>"#
        ));
        assert!(!is_line_icon(b"not an svg"));
    }

    /// The line-or-fill answer is read off each file once, when the index is built; drawing an icon looks it up and scans nothing.
    #[test]
    fn a_render_does_not_scan_the_svg_again() {
        let scans = || SCANS.with(std::cell::Cell::get);
        let before = scans();
        let built = build_index();
        assert_eq!(scans() - before, SET.len(), "one scan per file");
        assert!(built.values().any(|glyph| glyph.line));
        assert!(built.values().any(|glyph| !glyph.line));
        // The shared index may have been built by another test's thread; what matters is that looking up scans nothing.
        let _ = index();
        let after_index = scans();
        for _ in 0..50 {
            for name in symbolic_names() {
                let glyph = symbolic_glyph(name).expect("a file of the set");
                assert_eq!(glyph.line, built[name].line);
            }
            assert!(symbolic_glyph("audio-headset-symbolic").is_some());
        }
        assert_eq!(scans(), after_index, "a lookup scans no SVG");
    }

    /// The directory and the table list the same files.
    #[test]
    fn the_table_is_every_file_of_the_icon_directory() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/icons");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .expect("icons/ is readable")
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter_map(|name| name.strip_suffix(".svg").map(str::to_owned))
            .collect();
        files.sort();
        let mut names: Vec<&str> = symbolic_names().collect();
        names.sort();
        assert_eq!(files, names, "desktop/symbolic_set.rs and icons/ differ");
    }

    /// Every name the shell's `BinguxIconIndex.js` serves, which is the shell's own symbolic
    /// set, resolves here, except the files of the capture tool and the search engine logo,
    /// which belong to those surfaces and are not symbolic icons.
    #[test]
    fn every_name_the_shell_serves_resolves() {
        let index = include_str!("../../../../shell/bingux/BinguxIconIndex.js");
        let mut missing = Vec::new();
        for line in index.lines() {
            let Some(name) = line
                .trim()
                .strip_prefix('"')
                .and_then(|rest| rest.split('"').next())
            else {
                continue;
            };
            if line.trim().ends_with("true,") && symbolic_bytes(name).is_none() {
                missing.push(name.to_owned());
            }
        }
        assert!(
            missing.is_empty(),
            "the shell serves icons the set lacks: {missing:?}"
        );
    }

    #[test]
    fn every_alias_points_at_a_file() {
        for (alias, target) in ALIASES {
            assert!(
                index().contains_key(target),
                "{alias} points at {target}, which is not a file"
            );
        }
        assert!(symbolic_bytes(FALLBACK).is_some());
    }

    #[test]
    fn an_alias_draws_the_icon_it_stands_for() {
        assert_eq!(
            symbolic_bytes("audio-headset-symbolic"),
            symbolic_bytes("audio-headphones-symbolic")
        );
        assert_eq!(symbolic_bytes("no-such-icon"), None);
    }
}
