//! Full-colour application icons, found the way the shell finds them.
//!
//! The dock, search and the window switcher resolve an icon name through the
//! icon theme. This module does the same lookup from the Icon Theme
//! Specification, reading the theme's files itself (no GTK, no GIO), so a row
//! in Settings shows the icon the dock shows: the theme the desktop names
//! ([`crate::platform::appearance::icon_theme`]) and the themes it inherits,
//! then `hicolor`, then `/usr/share/pixmaps`. A name that is an absolute path
//! or a `file://` URI is used as that file, and a name of the bundled symbolic set is drawn from the set,
//! tinted, before the theme is asked. An icon that cannot be found is drawn as a tile with the
//! generic application glyph, never as an empty gap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use bytes::Bytes;
use freya::prelude::*;

use crate::icons::{self, Icon};
use crate::runtime::background_then;
use crate::style::*;
use crate::surface::use_tokens;

/// An icon file and whether it is a vector image. A vector icon is read
/// once, and carries its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconFile {
    pub path: PathBuf,
    pub svg: Option<Bytes>,
}

impl IconFile {
    fn new(path: PathBuf, vector: bool) -> Option<Self> {
        let svg = if vector {
            Some(Bytes::from(with_view_box(
                crate::runtime::read_file(&path).ok()?,
            )))
        } else {
            None
        };
        Some(Self { path, svg })
    }
}

/// Freya scales an SVG through its `viewBox`. Inkscape and other tools can
/// write only `width` and `height`, and Freya then draws the top-left corner
/// at full size. Add the `viewBox` those two numbers describe.
fn with_view_box(source: Vec<u8>) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(&source) else {
        return source;
    };
    let Some(start) = text.find("<svg") else {
        return source;
    };
    let Some(length) = text[start..].find('>') else {
        return source;
    };
    let tag = &text[start..start + length];
    if tag.contains("viewBox") {
        return source;
    }
    let number = |name: &str| -> Option<f32> {
        let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
        let value = tag[at..].split('"').next()?;
        value.trim_end_matches("px").parse().ok()
    };
    let (Some(width), Some(height)) = (number("width"), number("height")) else {
        return source;
    };
    let mut patched = text.to_string();
    patched.insert_str(start + 4, &format!(" viewBox=\"0 0 {width} {height}\""));
    patched.into_bytes()
}

/// One size directory of a theme, as `index.theme` describes it.
#[derive(Clone, Debug)]
struct SizeDir {
    path: PathBuf,
    size: u32,
    min: u32,
    max: u32,
    threshold: u32,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Fixed,
    Scalable,
    Threshold,
}

impl SizeDir {
    /// The distance between this directory and `size`, zero when it fits.
    fn distance(&self, size: u32) -> u32 {
        match self.kind {
            Kind::Fixed => self.size.abs_diff(size),
            Kind::Scalable => {
                if size < self.min {
                    self.min - size
                } else {
                    size.saturating_sub(self.max)
                }
            }
            Kind::Threshold => {
                let low = self.size.saturating_sub(self.threshold);
                let high = self.size + self.threshold;
                if size < low {
                    low - size
                } else {
                    size.saturating_sub(high)
                }
            }
        }
    }
}

/// A theme: the directories that hold icons and the themes it falls back to.
#[derive(Clone, Debug, Default)]
struct Theme {
    dirs: Vec<SizeDir>,
    inherits: Vec<String>,
}

/// Directories that hold `icons/<theme>` folders, most specific first.
fn icon_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = &home {
        roots.push(home.join(".icons"));
    }
    match std::env::var_os("XDG_DATA_HOME") {
        Some(dir) if !dir.is_empty() => roots.push(PathBuf::from(dir).join("icons")),
        _ => {
            if let Some(home) = &home {
                roots.push(home.join(".local/share/icons"));
            }
        }
    }
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let dirs = if dirs.is_empty() {
        "/usr/local/share:/usr/share".to_string()
    } else {
        dirs
    };
    roots.extend(
        dirs.split(':')
            .filter(|dir| !dir.is_empty())
            .map(|dir| Path::new(dir).join("icons")),
    );
    roots
}

/// A theme's size directories and parents. The `index.theme` in the first
/// root that has one describes the layout; every root is then searched for
/// those directories, so icons a user adds to `~/.local/share/icons/hicolor`
/// are found although that folder has no index of its own.
fn parse_theme(name: &str, roots: &[PathBuf]) -> Theme {
    let mut theme = Theme::default();
    let Some(text) = roots
        .iter()
        .find_map(|root| crate::runtime::read_to_string(root.join(name).join("index.theme")).ok())
    else {
        return theme;
    };
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            current = header.to_string();
        } else if let Some((key, value)) = line.split_once('=') {
            sections
                .entry(current.clone())
                .or_default()
                .insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    let Some(main) = sections.get("Icon Theme") else {
        return theme;
    };
    theme.inherits = main
        .get("Inherits")
        .map(|list| {
            list.split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();
    for dir in main
        .get("Directories")
        .map(String::as_str)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
    {
        let Some(section) = sections.get(dir) else {
            continue;
        };
        let number = |key: &str| section.get(key).and_then(|value| value.parse::<u32>().ok());
        // Skip HiDPI directories: the lookup asks for pixels, not scale.
        if number("Scale").unwrap_or(1) != 1 {
            continue;
        }
        let Some(size) = number("Size") else { continue };
        let kind = match section.get("Type").map(String::as_str) {
            Some("Fixed") => Kind::Fixed,
            Some("Scalable") => Kind::Scalable,
            _ => Kind::Threshold,
        };
        for root in roots {
            theme.dirs.push(SizeDir {
                path: root.join(name).join(dir),
                size,
                min: number("MinSize").unwrap_or(size),
                max: number("MaxSize").unwrap_or(size),
                threshold: number("Threshold").unwrap_or(2),
                kind,
            });
        }
    }
    theme
}

/// The icon theme the desktop names (`platform::appearance`: the portal,
/// `bingux.toml`, GTK's settings files, gsettings); Adwaita otherwise. Read
/// once.
fn current_theme() -> String {
    static NAME: LazyLock<String> = LazyLock::new(crate::platform::appearance::icon_theme);
    NAME.clone()
}

/// The theme search order: the current theme, what it inherits, `hicolor`.
fn theme_chain(roots: &[PathBuf]) -> Vec<(String, Theme)> {
    let mut chain: Vec<(String, Theme)> = Vec::new();
    let mut queue = vec![current_theme()];
    while let Some(name) = (!queue.is_empty()).then(|| queue.remove(0)) {
        if chain.iter().any(|(seen, _)| *seen == name) {
            continue;
        }
        let theme = parse_theme(&name, roots);
        queue.extend(theme.inherits.clone());
        chain.push((name, theme));
    }
    if !chain.iter().any(|(name, _)| name == "hicolor") {
        chain.push(("hicolor".to_string(), parse_theme("hicolor", roots)));
    }
    chain
}

fn file_in(dir: &Path, name: &str) -> Option<IconFile> {
    for (extension, vector) in [("svg", true), ("png", false)] {
        let path = dir.join(format!("{name}.{extension}"));
        if path.is_file() {
            return IconFile::new(path, vector);
        }
    }
    None
}

/// The file an icon name is: an absolute path, or a `file:` URI (a Steam game's cached icon is one, `AppIcon.qml` takes a `file://`
/// source as a file), which is decoded to its path here, once, for every caller of [`app_icon`].
fn named_file(name: &str) -> Option<PathBuf> {
    crate::platform::apps::path_of_file_uri(name)
        .or_else(|| name.starts_with('/').then(|| PathBuf::from(name)))
}

fn find(name: &str, size: u32) -> Option<IconFile> {
    if let Some(path) = named_file(name) {
        // An AppImage icon often has no extension: look at the first bytes.
        let vector = match path.extension() {
            Some(ext) => ext == "svg",
            None => crate::runtime::read_file(&path)
                .map(|bytes| bytes.starts_with(b"<?xml") || bytes.starts_with(b"<svg"))
                .unwrap_or(false),
        };
        return if path.is_file() {
            IconFile::new(path, vector)
        } else {
            None
        };
    }
    let roots = icon_roots();
    for (_, theme) in theme_chain(&roots) {
        let mut best: Option<(u32, IconFile)> = None;
        for dir in &theme.dirs {
            let distance = dir.distance(size);
            if best.as_ref().is_some_and(|(found, _)| *found <= distance) {
                continue;
            }
            if let Some(file) = file_in(&dir.path, name) {
                best = Some((distance, file));
            }
        }
        if let Some((_, file)) = best {
            return Some(file);
        }
    }
    let pixmaps = Path::new("/usr/share/pixmaps");
    file_in(pixmaps, name)
}

type Cache = Mutex<HashMap<(String, u32), Option<IconFile>>>;
static CACHE: LazyLock<Cache> = LazyLock::new(Default::default);

/// The tile an icon the theme lacks is drawn as: `fill` rounded by `radius`, with the generic application glyph, `glyph` px square
/// and in `ink`, in its middle. The SVG is made once per combination: the key is what the picture is cached under.
fn generic_tile(size: f32, radius: f32, fill: Color, glyph: f32, ink: Color) -> (String, Bytes) {
    static TILES: LazyLock<Mutex<HashMap<String, Bytes>>> = LazyLock::new(Default::default);
    let hex = |colour: Color| format!("#{:02x}{:02x}{:02x}", colour.r(), colour.g(), colour.b());
    let opacity = |colour: Color| f32::from(colour.a()) / 255.0;
    let key = format!(
        "generic-tile:{size}:{radius}:{}:{}:{glyph}:{}:{}",
        hex(fill),
        fill.a(),
        hex(ink),
        ink.a()
    );
    let Ok(mut tiles) = TILES.lock() else {
        return (key, Bytes::new());
    };
    let bytes = tiles
        .entry(key.clone())
        .or_insert_with(|| {
            // The glyph is 16 units square; its own file is a single `svg` element of paths, whose content is placed as it is.
            let file = String::from_utf8_lossy(Icon::Application.bytes()).into_owned();
            let inner = file
                .find('>')
                .zip(file.rfind("</svg>"))
                .map_or("", |(open, close)| &file[open + 1..close]);
            let offset = (size - glyph) / 2.0;
            Bytes::from(format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 {size} {size}\">\
                 <rect width=\"{size}\" height=\"{size}\" rx=\"{radius}\" ry=\"{radius}\" fill=\"{}\" fill-opacity=\"{}\"/>\
                 <g transform=\"translate({offset} {offset}) scale({})\" fill=\"{}\" fill-opacity=\"{}\">{inner}</g></svg>",
                hex(fill),
                opacity(fill),
                glyph / 16.0,
                hex(ink),
                opacity(ink),
            ))
        })
        .clone();
    (key, bytes)
}

/// The cached lookup for icon `name` at `size`, without scanning: `None`
/// when it has not been looked up yet. Cheap enough for render.
fn cached(name: &str, size: u32) -> Option<Option<IconFile>> {
    CACHE.lock().ok()?.get(&(name.to_string(), size)).cloned()
}

/// Find the file for icon `name` at about `size` physical pixels.
pub fn resolve(name: &str, size: u32) -> Option<IconFile> {
    if let Some(found) = cached(name, size) {
        return found;
    }
    let found = find(name, size);
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert((name.to_string(), size), found.clone());
    }
    found
}

/// The pixels the theme is asked for an icon drawn `size` logical pixels wide: twice that, so the icon stays sharp on a HiDPI
/// output.
fn asked_size(size: f32) -> u32 {
    (size * 2.0).ceil() as u32
}

/// Looks up the file of icon `name` as [`app_icon`] of `size` will ask for it, into the cache the component reads, so that the
/// first frame that draws the icon finds its file and does not draw an empty tile while a worker looks. The lookup reads
/// directories: call it on a worker, never on the thread that draws. A bundled symbolic name has no file to look up. The size is
/// the regular class's: a worker is outside any Freya context and cannot read the window's density.
pub fn warm(name: &str, size: IconSize) {
    if name.is_empty() || crate::desktop::symbolic_bytes(name).is_some() {
        return;
    }
    let _ = resolve(name, asked_size(size.px_in(SizeClass::Regular)));
}

/// The file for icon `name` at `size`. A cached result is used at once; an
/// uncached one is looked up on a background thread, and the result is `None`
/// while it runs. `Some(file)` holds `None` when the theme has no such icon.
/// The lookup scans icon directories, so it must never run in render.
fn use_resolved(name: &str, size: u32) -> Option<Option<IconFile>> {
    let key = (name.to_string(), size);
    let found = use_state::<Option<((String, u32), Option<IconFile>)>>(|| None);
    use_side_effect_with_deps(&key, move |key: &(String, u32)| {
        if key.0.is_empty() || cached(&key.0, key.1).is_some() {
            return;
        }
        let mut found = found;
        let looked_up = key.clone();
        let done = key.clone();
        background_then(
            move || resolve(&looked_up.0, looked_up.1),
            move |file| found.set(Some((done, file))),
        );
    });
    if let Some(file) = cached(name, size) {
        return Some(file);
    }
    let current = found.read();
    match &*current {
        Some((looked_up, file)) if *looked_up == key => Some(file.clone()),
        _ => None,
    }
}

/// An application the user can choose: the key the caller gets back, the
/// label to show, and the icon name from its desktop entry. It is the only
/// way to put an application in a menu ([`crate::shell::app_menu_items`]) or a
/// dropdown ([`crate::controls::app_dropdown`]), so a list of applications
/// cannot be built without its icons. An empty or unknown `icon` shows the
/// generic application glyph, never an empty slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppChoice {
    pub key: String,
    pub label: String,
    pub icon: String,
}

impl AppChoice {
    pub fn new(key: impl Into<String>, label: impl Into<String>, icon: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            icon: icon.into(),
        }
    }
}

/// What an application icon slot shows. The slot is always the same size, so
/// a row never moves between states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconSlot {
    /// The lookup is still running: an empty tile.
    Pending,
    /// The theme has the icon: the icon.
    Found,
    /// No icon name, or none in the theme: the generic application glyph.
    Generic,
}

/// The state of the slot for icon `name` given the lookup `found`.
pub(crate) fn slot_of(name: &str, found: &Option<Option<IconFile>>) -> IconSlot {
    if name.is_empty() {
        return IconSlot::Generic;
    }
    match found {
        None => IconSlot::Pending,
        Some(Some(_)) => IconSlot::Found,
        Some(None) => IconSlot::Generic,
    }
}

/// An application icon of `size` for the icon name `name`.
pub fn app_icon(name: impl Into<String>, size: IconSize) -> AppIcon {
    AppIcon {
        name: name.into(),
        size,
        edge: None,
        shadow: None,
        cut_outs: Vec::new(),
        desaturate: 0.0,
    }
}

#[derive(PartialEq)]
pub struct AppIcon {
    name: String,
    size: IconSize,
    edge: Option<f32>,
    shadow: Option<SilhouetteShadow>,
    cut_outs: Vec<CutOut>,
    desaturate: f32,
}

impl AppIcon {
    /// Draw the icon in a square of `edge` logical pixels instead of the size token's, for a row whose
    /// icon slot is not one of the steps (a launcher result's 34 px).
    pub fn edge(mut self, edge: f32) -> Self {
        self.edge = Some(edge);
        self
    }

    /// Cast a soft shadow of the icon's own shape (its transparency, not its square), under it. The icon is cut and greyed first,
    /// then shadowed, so the shadow follows what is left of it.
    pub fn silhouette_shadow(mut self, shadow: SilhouetteShadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    /// Take rounded rectangles out of the icon, in logical pixels from its top left corner: a badge over it leaves a clear ring
    /// round itself, and what is behind the icon shows through it.
    pub fn cut_outs(mut self, cut_outs: Vec<CutOut>) -> Self {
        self.cut_outs = cut_outs;
        self
    }

    /// Draw the icon less colourful: `0.0` as it is, `1.0` grey (a launch that failed).
    pub fn desaturate(mut self, amount: f32) -> Self {
        self.desaturate = amount;
        self
    }

    fn effects(&self) -> bool {
        self.shadow.is_some() || !self.cut_outs.is_empty() || self.desaturate > 0.0
    }
}

impl Component for AppIcon {
    fn render(&self) -> impl IntoElement {
        let (drawn, has_effects) = self.drawn();
        if has_effects || !self.effects() {
            return drawn;
        }
        let size = self.edge.unwrap_or_else(|| self.size.px());
        rect()
            .width(Size::px(size))
            .height(Size::px(size))
            .cut_outs(self.cut_outs.clone())
            .desaturate((self.desaturate > 0.0).then_some(self.desaturate))
            .silhouette_shadow(self.shadow)
            .child(drawn)
            .into_element()
    }
}

impl AppIcon {
    /// `viewer` with the icon's effects. A picture viewer draws them into its picture on a worker once its raster is in and draws
    /// that picture from then on, so a docked icon's shadow costs one image draw a frame and not a blur (see
    /// `freya_components::baked`).
    fn with_effects<V: EffectExt>(&self, viewer: V) -> V {
        viewer
            .cut_outs(self.cut_outs.clone())
            .desaturate((self.desaturate > 0.0).then_some(self.desaturate))
            .silhouette_shadow(self.shadow)
    }

    /// The icon alone, and whether it has its effects already: an icon from a file has them, in its picture, and so has the tile of
    /// an icon the theme has not got when there are effects to draw (it is one picture of the tile and its glyph). The tile of a
    /// slot still looking its icon up and a bundled glyph have none yet: [`Component::render`] draws them in a layer of their own.
    fn drawn(&self) -> (Element, bool) {
        let tokens = use_tokens();
        let size = self.edge.unwrap_or_else(|| self.size.px());
        // A name of the bundled symbolic set (a notification's `dialog-error-symbolic`, a service's own glyph) is drawn from the
        // set, before and without the theme: the theme's file for it is a fixed dark fill that vanishes on a dark card, and a
        // theme that has none leaves a blank slot. It is tinted like every symbolic icon (`BinguxIcons.source`).
        let bundled = crate::desktop::symbolic_bytes(&self.name).is_some();
        // The hook runs for every name, so its count does not change when the name does; a bundled one looks nothing up.
        let looked_up = if bundled { "" } else { self.name.as_str() };
        let found = use_resolved(looked_up, asked_size(size));
        if bundled {
            return (
                crate::desktop::symbolic_icon(self.name.clone())
                    .edge(size)
                    .into_element(),
                false,
            );
        }
        let found = if slot_of(&self.name, &found) == IconSlot::Generic {
            Some(None)
        } else {
            found
        };
        match found {
            Some(Some(IconFile {
                path,
                svg: Some(bytes),
            })) => (
                self.with_effects(crate::icons::off_thread(
                    SvgViewer::new((path, bytes))
                        .width(Size::px(size))
                        .height(Size::px(size)),
                    Paint::Text.color(&tokens),
                ))
                // Rasterised on a worker, and keyed on the text colour from
                // the first draw, so the viewer does not rasterise a second
                // time when it learns the inherited colour.
                .into_element(),
                true,
            ),
            Some(Some(IconFile { path, svg: None })) => (
                self.with_effects(
                    ImageViewer::new(path)
                        .width(Size::px(size))
                        .height(Size::px(size)),
                )
                .into_element(),
                true,
            ),
            // The lookup is still running: an empty tile of the same size, so
            // the row does not jump when the icon arrives.
            None => (
                rect()
                    .width(Size::px(size))
                    .height(Size::px(size))
                    .tw(
                        &tokens,
                        &[
                            bg(Paint::Control),
                            rounded(if self.size == IconSize::AppLarge {
                                Radius::Card
                            } else {
                                Radius::Control
                            }),
                        ],
                    )
                    .into_element(),
                false,
            ),
            // No icon in the theme, and effects to draw: the same tile and glyph as one picture, so that its effects are baked
            // into it on a worker like those of an icon from a file. Drawn live, the shadow is a blur over a layer in every
            // frame (about 12 ms for a dock icon), and a dock of such tiles is a slow turn of the plugin thread whenever it paints.
            Some(None) if self.effects() => {
                let (radius, glyph) = if self.size == IconSize::AppLarge {
                    (Radius::Card, IconSize::Hero)
                } else {
                    (Radius::Control, IconSize::Control)
                };
                let ink = Paint::Muted.color(&tokens);
                let (key, svg) = generic_tile(
                    size,
                    radius.px(),
                    Paint::Control.color(&tokens),
                    glyph.px(),
                    ink,
                );
                (
                    self.with_effects(crate::icons::off_thread(
                        SvgViewer::new((key, svg))
                            .width(Size::px(size))
                            .height(Size::px(size)),
                        ink,
                    ))
                    .into_element(),
                    true,
                )
            }
            // No icon in the theme: a plain tile with the generic glyph.
            Some(None) => (
                rect()
                    .width(Size::px(size))
                    .height(Size::px(size))
                    .tw(
                        &tokens,
                        &[
                            bg(Paint::Control),
                            rounded(if self.size == IconSize::AppLarge {
                                Radius::Card
                            } else {
                                Radius::Control
                            }),
                            center(),
                        ],
                    )
                    .child(icons::icon(
                        Icon::Application,
                        if self.size == IconSize::AppLarge {
                            IconSize::Hero
                        } else {
                            IconSize::Control
                        },
                        Paint::Muted.color(&tokens),
                    ))
                    .into_element(),
                false,
            ),
        }
    }
}

/// An icon of `size` drawn from raw pixels (`width` x `height`, straight-alpha RGBA, row by row): what an application hands over
/// when it has no icon name, such as a tray item's pixmap.
pub fn pixmap_icon(width: u32, height: u32, rgba: &[u8], size: IconSize) -> PixmapIcon {
    PixmapIcon {
        png: Bytes::from(png_of(width, height, rgba)),
        size,
    }
}

#[derive(PartialEq)]
pub struct PixmapIcon {
    png: Bytes,
    size: IconSize,
}

impl Component for PixmapIcon {
    fn render(&self) -> impl IntoElement {
        let size = self.size.px();
        ImageViewer::new(self.png.clone())
            .width(Size::px(size))
            .height(Size::px(size))
    }
}

/// The CRC-32 of each byte value, as PNG chunks use it (polynomial 0xEDB88320, reflected).
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

/// `rgba` as a PNG file of stored (uncompressed) blocks: the pixels are small and already in memory, so no compressor is needed.
fn png_of(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc = !0u32;
        for byte in &out[start..] {
            crc = CRC_TABLE[usize::from((crc as u8) ^ *byte)] ^ (crc >> 8);
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let stride = width as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for row in rgba.chunks(stride.max(1)).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (index, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(index + 1 == blocks.len()));
        zlib.extend_from_slice(&(block.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    // Adler-32, reduced once for each 5552 bytes: the most that cannot overflow a `u32` between two reductions.
    let (mut a, mut b) = (1u32, 0u32);
    for block in raw.chunks(5552) {
        for byte in block {
            a += u32::from(*byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod warm_tests {
    use super::*;

    /// A worker has no Freya context: `warm` must not read the window's density there (it panicked once, killing the thread).
    #[test]
    fn warm_runs_on_a_thread_outside_freya() {
        std::thread::spawn(|| {
            warm("warm-test-no-such-icon", IconSize::Large);
            warm("warm-test-no-such-icon", IconSize::App);
        })
        .join()
        .expect("warm does not panic off the Freya thread");
        let asked = asked_size(IconSize::Large.px_in(SizeClass::Regular));
        assert!(cached("warm-test-no-such-icon", asked).is_some());
    }
}

#[cfg(test)]
mod pixmap_tests {
    use super::*;

    #[test]
    fn the_png_of_a_pixmap_decodes_to_the_same_pixels() {
        use freya::engine::prelude::{SkData, SkImage};
        let pixels: Vec<u8> = (0..4 * 3 * 4).map(|n| (n * 7) as u8).collect();
        let png = png_of(4, 3, &pixels);
        let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the file decodes");
        assert_eq!((image.width(), image.height()), (4, 3));
    }

    /// A pixmap bigger than one Adler block and one stored block (65535 bytes): the checksums are reduced between blocks, and the
    /// decoder, which checks both, accepts the file.
    #[test]
    fn a_large_pixmap_keeps_valid_checksums() {
        use freya::engine::prelude::{SkData, SkImage};
        let (width, height) = (200usize, 120usize);
        let pixels: Vec<u8> = (0..width * height * 4)
            .map(|n| (n * 31 + n / 7) as u8)
            .collect();
        let png = png_of(width as u32, height as u32, &pixels);
        let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the file decodes");
        assert_eq!((image.width(), image.height()), (200, 120));
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    fn file() -> IconFile {
        IconFile {
            path: PathBuf::from("/x.png"),
            svg: None,
        }
    }

    #[test]
    fn a_running_lookup_is_a_placeholder_and_a_miss_is_the_generic_glyph() {
        assert_eq!(slot_of("vlc", &None), IconSlot::Pending);
        assert_eq!(slot_of("vlc", &Some(Some(file()))), IconSlot::Found);
        assert_eq!(slot_of("vlc", &Some(None)), IconSlot::Generic);
    }

    #[test]
    fn an_empty_name_is_the_generic_glyph_at_once() {
        assert_eq!(slot_of("", &None), IconSlot::Generic);
        assert_eq!(slot_of("", &Some(Some(file()))), IconSlot::Generic);
    }

    #[test]
    fn a_file_uri_names_the_file_it_points_at_as_a_path_does() {
        let dir = std::env::temp_dir().join(format!("bingux-ui-icon-uri-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory for the icon");
        let path = dir.join("a game %1.png");
        std::fs::write(&path, b"not decoded here").expect("the icon is written");
        let uri = crate::platform::apps::file_uri(&path);
        assert!(uri.starts_with("file:///") && uri.contains("%20"), "{uri}");
        let by_path = resolve(path.to_str().expect("a UTF-8 path"), 64).expect("the path is found");
        let by_uri = resolve(&uri, 64).expect("the URI is found");
        assert_eq!(by_uri, by_path);
        assert_eq!(by_uri.path, path);
        // A file that is not there, and a host that is not this machine, are not found (and do not go to the theme as a name).
        assert_eq!(resolve("file:///no/such/dir/icon.png", 64), None);
        assert_eq!(resolve("file://elsewhere/tmp/icon.png", 64), None);
    }

    #[test]
    fn a_choice_keeps_its_icon_name() {
        let choice = AppChoice::new("a.desktop", "A", "a-icon");
        assert_eq!(choice.icon, "a-icon");
    }
}

/// A list of applications in a menu, a context menu or a dropdown shows each
/// application's icon. The API makes it hard to forget (`AppChoice`,
/// `app_menu_items`, `app_dropdown` are the only ways in); this test checks
/// the source of the whole workspace for the ways around it.
#[cfg(test)]
mod enforcement_tests {
    use crate::source_scan::workspace_code;

    /// Where a list of applications comes from.
    const APP_SOURCES: &[&str] = &[
        "apps_for(",
        "installed()",
        "open_with::",
        "DesktopAppInfo",
        "AppEntry",
        "DesktopApp",
    ];
    /// What builds a menu or a dropdown option list.
    const LIST_BUILDERS: &[&str] = &["menu_item(", "submenu(", "dropdown(", "Row::Sub("];
    /// What puts an application's icon on the rows of such a list.
    const ICON_PATHS: &[&str] = &["app_menu_item", "AppChoice", "app_dropdown", "leading_app"];
    /// Files that read applications and build menus, but whose menus do not
    /// list applications, each with the reason.
    const NOT_APP_LISTS: &[(&str, &str)] = &[
        (
            "apps/settings/src/pages/applications.rs",
            "the menus are the actions of one application's row, and every row has its icon (leading_app)",
        ),
        (
            "apps/settings/src/pages/sound.rs",
            "the dropdowns list audio devices; the per-application rows have their icons (leading app)",
        ),
    ];

    #[test]
    fn every_list_of_applications_carries_icons() {
        let mut problems = Vec::new();
        for (relative, code) in workspace_code() {
            let code = code.as_str();
            if !relative.ends_with("controls/dropdown.rs") && code.contains("OptionIcon::App(") {
                problems.push(format!(
                    "{relative}: OptionIcon::App outside the dropdown; use app_dropdown"
                ));
            }
            if !relative.ends_with("app_icon.rs") && code.contains(".app_icons(") {
                problems.push(format!(
                    "{relative}: .app_icons(..) was removed; use app_dropdown(Vec<AppChoice>, ..)"
                ));
            }
            let reads_apps = APP_SOURCES.iter().any(|token| code.contains(token));
            let builds_lists = LIST_BUILDERS.iter().any(|token| code.contains(token));
            let has_icons = ICON_PATHS.iter().any(|token| code.contains(token));
            let allowed = NOT_APP_LISTS
                .iter()
                .any(|(file, _)| relative.ends_with(file));
            if reads_apps && builds_lists && !has_icons && !allowed {
                problems.push(format!(
                    "{relative}: reads applications and builds a menu or dropdown without app icons; \
                     use AppChoice with app_menu_items or app_dropdown"
                ));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
