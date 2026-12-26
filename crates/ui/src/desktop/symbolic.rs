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

static INDEX: LazyLock<HashMap<&'static str, &'static [u8]>> =
    LazyLock::new(|| SET.iter().copied().collect());

fn index() -> &'static HashMap<&'static str, &'static [u8]> {
    &INDEX
}

/// The SVG of the icon `name` names, after the aliases, or `None` when the set has no such
/// file.
pub fn symbolic_bytes(name: &str) -> Option<&'static [u8]> {
    let canonical = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map_or(name, |(_, target)| *target);
    index().get(canonical).copied()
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
        let bytes = symbolic_bytes(&self.name)
            .or_else(|| symbolic_bytes(FALLBACK))
            .unwrap_or(&[]);
        let edge = self.edge.unwrap_or_else(|| self.size.px());
        let viewer = SvgViewer::new(ImageSource::from((bytes.as_ptr() as usize, bytes)))
            .width(Size::px(edge))
            .height(Size::px(edge))
            .fill(colour);
        crate::icons::off_thread(viewer, colour)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file of the set is a filled glyph: its tint goes to the fill, so a file that draws with a stroke would not follow the
    /// theme. The icons are the fork's outlines, never strokes.
    #[test]
    fn every_file_of_the_set_is_a_filled_glyph() {
        for name in symbolic_names() {
            let svg = std::str::from_utf8(symbolic_bytes(name).expect("a file of the set"))
                .expect("an SVG is text");
            assert!(
                !svg.contains("stroke="),
                "{name} draws with a stroke; the set holds filled outlines"
            );
        }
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
    /// set, resolves here.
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
