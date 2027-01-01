//! Design tokens for Bingux application windows.
//!
//! Accent colours and the colour-scheme rule follow `shell/bingux/Theme.qml`.
//! Surfaces are opaque: an application window has no blurred backdrop, so
//! every layer is a fixed grey and interaction states are white overlays.
//! Nothing outside this module hard-codes a colour, size, radius or duration;
//! components read them from [`Tokens`].

pub use crate::contrast::on_colour;
use crate::contrast::{AA_LARGE, AA_TEXT, AAA_TEXT, composite, ensure_contrast, on_colour_over};
use crate::task::use_resource;
use freya::prelude::*;

/// The shell's own font.
const DEFAULT_FONT_FAMILY: &str = "Adwaita Sans";
/// Width below which the window is laid out as a phone: the list of pages is
/// a screen of its own and the window buttons are hidden.
pub const NARROW_BELOW: f32 = 740.0;
/// The phone preview's window size, in logical pixels. A device preview asks
/// the window for this size and lays the page out in a column this wide.
pub const PHONE_PREVIEW_SIZE: (f32, f32) = (390.0, 800.0);
/// Window default and minimum size.
pub const WINDOW_SIZE: (f32, f32) = (1000.0, 740.0);
pub const WINDOW_MIN_SIZE: (f32, f32) = (360.0, 420.0);

/// Accent names understood by GNOME's `accent-color` key, with the same RGB
/// values as `Theme.qml`'s `accentColorFor` table.
const ACCENTS: [(&str, [f32; 3]); 9] = [
    ("blue", [0.208, 0.518, 0.894]),
    ("teal", [0.129, 0.565, 0.643]),
    ("green", [0.227, 0.580, 0.290]),
    ("yellow", [0.784, 0.533, 0.000]),
    ("orange", [0.929, 0.357, 0.000]),
    ("red", [0.902, 0.176, 0.259]),
    ("pink", [0.835, 0.380, 0.600]),
    ("purple", [0.569, 0.255, 0.675]),
    ("slate", [0.435, 0.514, 0.588]),
];

/// The accent name used when GNOME reports none, or an unknown one.
pub const DEFAULT_ACCENT: &str = "blue";

/// Names of all accent colours, in picker order.
pub fn accent_names() -> impl Iterator<Item = &'static str> {
    ACCENTS.iter().map(|(name, _)| *name)
}

/// Base RGB for a GNOME accent name (`Theme.qml accentColorFor`).
fn accent_base(name: &str) -> [f32; 3] {
    ACCENTS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, rgb)| *rgb)
        .unwrap_or(ACCENTS[0].1)
}

/// Accent colour for a GNOME accent name. In the dark colour scheme the base
/// colour is lightened 22% towards white, exactly as `Theme.qml` does.
pub fn accent_for(name: &str, dark: bool) -> Color {
    let base = accent_base(name);
    let rgb = if dark {
        base.map(|channel| channel + (1.0 - channel) * 0.22)
    } else {
        base
    };
    rgba(rgb[0], rgb[1], rgb[2], 1.0)
}

/// Converts float channels (0..1) to a Freya colour, rounding to 8 bits.
pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    let to8 = |channel: f32| (channel * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::from((to8(r), to8(g), to8(b), to8(a)))
}

/// Colour scheme read from `org.gnome.desktop.interface color-scheme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Default,
    PreferLight,
    PreferDark,
}

impl Scheme {
    /// Parses a gsettings value such as `'prefer-dark'`. Unknown values give
    /// `PreferDark`, which is the shell default in `Theme.qml`.
    pub fn from_gsettings(raw: &str) -> Self {
        match raw.trim().trim_matches('\'') {
            "default" => Self::Default,
            "prefer-light" => Self::PreferLight,
            _ => Self::PreferDark,
        }
    }

    /// The gsettings string for this scheme.
    pub fn gsettings_value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::PreferLight => "prefer-light",
            Self::PreferDark => "prefer-dark",
        }
    }

    /// Whether the dark-scheme accent rule applies.
    pub fn is_dark(self) -> bool {
        matches!(self, Self::PreferDark)
    }
}

/// The tokens derived so far, by accent, whether the scheme is dark and whether contrast is increased: deriving
/// searches lightness, so each is made once.
type DerivedCache = std::sync::Mutex<std::collections::HashMap<(&'static str, bool, bool), Tokens>>;

/// Resolved colours and motion settings for one accent and scheme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub accent: Color,
    pub accent_name: &'static str,
    pub scheme: Scheme,
    /// The colour scheme of the window, or of the GNOME session, these tokens were made in:
    /// `scheme` itself, except in the tokens of [`Tokens::desktop`], whose `scheme` is always
    /// dark and whose accent still follows this one.
    pub window_scheme: Scheme,
    pub reduced_motion: bool,
    /// Increase contrast is on: the palette was derived for it (text at 7:1,
    /// edges that show), and control fills draw an outline.
    pub high_contrast: bool,
    /// Reduce transparency is on: surfaces that let content show through are
    /// opaque.
    pub reduce_transparency: bool,
    /// Page background.
    pub bg: Color,
    /// Window frame and header bars.
    pub surface: Color,
    /// Sidebar background.
    pub sidebar: Color,
    /// The recess behind a viewer's content (an image, a PDF page): one step
    /// darker than `bg`, so the page or picture stands out of it.
    pub recess: Color,
    /// The tab strip: the band above the browsing frame, a third tone that is
    /// neither the content (`bg`) nor the chrome (`sidebar`), so the strip
    /// reads as outside the window's boundary. The selected tab takes the
    /// chrome tone to join the toolbar under it.
    pub strip: Color,
    /// Fill of the group cards, dialogs and popovers.
    pub elevated: Color,
    /// Fill of buttons, fields, dropdowns and segmented controls. One step
    /// lighter than `elevated`, so a control stays visible on a card.
    /// Hover and press are the state layers over it.
    pub control: Color,
    /// The selected segment of a segmented control: one step lighter than
    /// `control` in both schemes, so the choice reads as raised off its track.
    pub raised: Color,
    /// Hairline between rows and between panes.
    pub separator: Color,
    /// Group surface for lists on the page.
    pub card: Color,
    /// Overlays for pointer hover, press and the selected sidebar item.
    pub hover: Color,
    pub pressed: Color,
    pub selection: Color,
    pub border: Color,
    pub outline: Color,
    pub text: Color,
    pub muted: Color,
    pub bar_divider: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    /// The accent fill and the danger fill are so close in hue that a filled
    /// destructive button would look like the primary one (a red accent). A
    /// destructive button then takes the tinted treatment instead: danger
    /// ink on a danger-tinted fill. True when the two OKLCH hues are within
    /// 25 degrees.
    pub danger_near_accent: bool,
    /// Text and icons on a filled surface: the surface colour darkened (or,
    /// on a dark fill, near-white) by [`on_colour_over`] to reach AA, and AAA
    /// where the hue allows, at rest, hover and press. They follow the
    /// accent, so they follow the user's choice.
    pub on_accent: Color,
    pub on_danger: Color,
    pub on_success: Color,
    pub on_warning: Color,
    /// Text on the floating surface (tooltips, toasts, the status line).
    pub on_floating: Color,
    /// The accent, danger, success and warning colours as text and icons on
    /// the layers of the scheme: the same hue, moved in lightness until
    /// every layer gives 4.5:1. The plain tokens stay for fills.
    pub accent_ink: Color,
    pub danger_ink: Color,
    pub success_ink: Color,
    pub warning_ink: Color,
    /// The danger colour as text on the floating surface.
    pub danger_on_floating: Color,
    /// The colours of a banner or toast of each [`BannerKind`]; read one with
    /// [`Tokens::notice`].
    pub notice: [NoticePalette; 5],
    /// The keyboard focus ring and the error ring: accent and danger moved
    /// until they show 3:1 on every layer and on the raised control fill.
    /// The fills behind a search hit and the current hit: the warning colour
    /// kept dark (or light) enough that `text` reads on them.
    pub search_hit: Color,
    pub search_current: Color,
    pub focus_ring: Color,
    pub error_ring: Color,
    pub floating: Color,
    pub floating_outline: Color,
    /// Opaque surface for menus and popovers that float over content.
    pub popover: Color,
    /// Syntax colours for markup in the inspector's DOM tree.
    pub syntax_tag: Color,
    pub syntax_attr: Color,
    pub syntax_value: Color,
    pub syntax_text: Color,
    pub syntax_comment: Color,
}

impl Tokens {
    /// Builds the palette for an accent name and colour scheme.
    ///
    /// The layers follow GNOME: the content is the base layer, the sidebar
    /// sits one step off it, and the group cards, controls and popups step
    /// up from there. Hover, press and selection are white (dark) or black
    /// (light) overlays, so they read on every layer.
    ///
    /// Increase contrast and reduce transparency come from the preferences in
    /// force ([`crate::access::Access::current`]); [`Tokens::with_access`]
    /// gives them explicitly.
    pub fn new(accent_name: &'static str, scheme: Scheme, reduced_motion: bool) -> Self {
        let access = crate::access::Access::current();
        Self::with_access(
            accent_name,
            scheme,
            crate::access::Access {
                reduced_motion,
                ..access
            },
        )
    }

    /// The palette for an accent and scheme under the given accessibility
    /// preferences. Its text scale is not read: text size is process-wide
    /// ([`crate::access::set`]).
    pub fn with_access(
        accent_name: &'static str,
        scheme: Scheme,
        access: crate::access::Access,
    ) -> Self {
        // Deriving the contrast-safe colours searches lightness, so each
        // accent, scheme and contrast is derived once.
        static DERIVED: std::sync::OnceLock<DerivedCache> = std::sync::OnceLock::new();
        let key = (accent_name, scheme.is_dark(), access.high_contrast);
        let cache = DERIVED.get_or_init(Default::default);
        let cached = cache.lock().ok().and_then(|map| map.get(&key).copied());
        let derived = cached.unwrap_or_else(|| {
            let fresh = Self::derive(accent_name, scheme, false, access.high_contrast);
            if let Ok(mut map) = cache.lock() {
                map.insert(key, fresh);
            }
            fresh
        });
        Self {
            scheme,
            window_scheme: scheme,
            reduced_motion: access.reduced_motion,
            reduce_transparency: access.reduce_transparency,
            ..derived
        }
    }

    /// These tokens as the shell's desktop draws with them (`Theme.qml`): the surfaces are the
    /// dark ones in every colour scheme, and the colour scheme only changes the accent, which is
    /// the GNOME accent as it is, and lifted 22 % towards white under `prefer-dark`
    /// (`accentColorFor`). So `scheme` is always dark, `accent` is exactly the QML's colour for
    /// this accent and [`window_scheme`](Self::window_scheme), and the colours made from the
    /// accent (`on_accent`, `focus_ring`, ..) are made for it on the dark palette. The accent is
    /// not nudged for contrast against a light layer, as an app's is: no light layer is drawn.
    ///
    /// Motion and transparency are kept as they are, and it is idempotent, so a desktop scope
    /// may sit inside another or inside [`Tokens::flat_desktop`]'s.
    /// [`crate::desktop::desktop_scope`] provides it to a desktop tree.
    pub fn desktop(&self) -> Self {
        static DERIVED: std::sync::OnceLock<DerivedCache> = std::sync::OnceLock::new();
        let key = (
            self.accent_name,
            self.window_scheme.is_dark(),
            self.high_contrast,
        );
        let cache = DERIVED.get_or_init(Default::default);
        let cached = cache.lock().ok().and_then(|map| map.get(&key).copied());
        let derived = cached.unwrap_or_else(|| {
            let accent = accent_for(self.accent_name, self.window_scheme.is_dark());
            let fresh = Self::derive_for(
                self.accent_name,
                Scheme::PreferDark,
                false,
                self.high_contrast,
                Some(accent),
            );
            if let Ok(mut map) = cache.lock() {
                map.insert(key, fresh);
            }
            fresh
        });
        Self {
            window_scheme: self.window_scheme,
            reduced_motion: self.reduced_motion,
            reduce_transparency: self.reduce_transparency,
            ..derived
        }
    }

    pub(crate) fn derive(
        accent_name: &'static str,
        scheme: Scheme,
        reduced_motion: bool,
        high_contrast: bool,
    ) -> Self {
        Self::derive_for(accent_name, scheme, reduced_motion, high_contrast, None)
    }

    /// [`derive`](Self::derive), with `exact_accent` as the accent when there is one: the colour
    /// as given, not moved for contrast against the layers.
    fn derive_for(
        accent_name: &'static str,
        scheme: Scheme,
        reduced_motion: bool,
        high_contrast: bool,
        exact_accent: Option<Color>,
    ) -> Self {
        let accent = accent_for(accent_name, scheme.is_dark());
        let p = match (scheme.is_dark(), high_contrast) {
            (true, false) => Palette::dark(),
            (false, false) => Palette::light(),
            (true, true) => Palette::dark().high_contrast(true),
            (false, true) => Palette::light().high_contrast(false),
        };
        let floating = rgba(0.12, 0.12, 0.13, 1.0);
        // Fills that stand for state (accent, status colours) and the edges
        // of controls must show against every layer: 3:1 (WCAG 1.4.11). The
        // hue stays; only lightness moves, and only where it has to.
        let layers = p.layers();
        let fill = |colour: Color| fit_fill(ensure_contrast(colour, &layers, AA_LARGE), &p);
        let accent = exact_accent.unwrap_or_else(|| fill(accent));
        let (success, warning, danger) = (fill(p.success), fill(p.warning), fill(p.danger));
        let outline = ensure_contrast(p.outline, &layers, p.edge_min());
        Self {
            accent,
            accent_name,
            scheme,
            window_scheme: scheme,
            reduced_motion,
            high_contrast,
            reduce_transparency: false,
            bg: p.content,
            surface: p.content,
            sidebar: p.sidebar,
            recess: p.recess,
            strip: p.strip,
            elevated: p.card,
            control: p.control,
            raised: p.raised,
            separator: p.separator,
            card: p.card,
            hover: p.hover,
            pressed: p.pressed,
            selection: p.selection,
            border: p.border,
            outline,
            text: p.text,
            muted: p.readable(p.muted),
            bar_divider: p.separator,
            success,
            warning,
            danger,
            danger_near_accent: danger_near_accent(accent, danger),
            on_accent: on_fill(accent, &p),
            on_danger: on_fill(danger, &p),
            on_success: on_fill(success, &p),
            on_warning: on_fill(warning, &p),
            on_floating: on_colour(composite(floating, p.content)),
            notice: notice_palettes(
                scheme.is_dark(),
                [accent, success, warning, danger],
                floating,
                on_colour(composite(floating, p.content)),
                &p,
            ),
            danger_on_floating: ensure_contrast(
                danger,
                &[composite(floating, p.content)],
                p.text_min(),
            ),
            accent_ink: text_ink(accent, &p),
            // The danger ink is also the label of a tinted destructive button
            // (`danger_near_accent`): it holds on the danger tint at rest and
            // under the hover and press layers.
            danger_ink: text_ink_also(
                danger,
                &p,
                &fill_states(composite(danger.with_af32(0.12), p.card), &p),
            ),
            success_ink: text_ink(success, &p),
            warning_ink: text_ink(warning, &p),
            search_hit: highlight(warning, 0.30, &p),
            search_current: highlight(warning, 0.65, &p),
            focus_ring: ring_colour(accent, &p),
            error_ring: ring_colour(danger, &p),
            floating,
            floating_outline: rgba(1.0, 1.0, 1.0, 0.16),
            popover: p.popup,
            syntax_tag: p.readable(p.syntax_tag),
            syntax_attr: p.readable(p.syntax_attr),
            syntax_value: p.readable(p.syntax_value),
            syntax_text: p.readable(p.syntax_text),
            syntax_comment: p.readable(p.syntax_comment),
        }
    }

    /// The accessibility preferences these tokens were made under, with the
    /// text scale in force: what a second palette (a light and a dark
    /// specimen side by side) is made with to match this one.
    pub fn access(&self) -> crate::access::Access {
        crate::access::Access {
            reduced_motion: self.reduced_motion,
            high_contrast: self.high_contrast,
            reduce_transparency: self.reduce_transparency,
            text_scale: crate::access::text_scale(),
        }
    }

    /// The accent as `0xAARRGGBB`, for a consumer outside the UI that wants a
    /// number: a web page's `AccentColor`, a launcher's highlight.
    pub fn accent_argb(&self) -> u32 {
        u32::from(self.accent.a()) << 24
            | u32::from(self.accent.r()) << 16
            | u32::from(self.accent.g()) << 8
            | u32::from(self.accent.b())
    }

    /// Duration in milliseconds, zero when reduced motion is enabled.
    pub fn motion(&self, ms: u64) -> u64 {
        if self.reduced_motion { 0 } else { ms }
    }

    /// The colours of a notice of `kind`.
    pub fn notice(&self, kind: BannerKind) -> NoticePalette {
        self.notice[kind.index()]
    }
}

/// The kind of notice a banner or toast carries. It sets every colour of
/// the notice: the fill, the ink, the edge and the action button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BannerKind {
    /// The dark floating surface of a toast, with a light action button.
    Neutral,
    /// The accent hue.
    Info,
    Success,
    Warning,
    Error,
}

impl BannerKind {
    pub const ALL: [BannerKind; 5] = [
        BannerKind::Neutral,
        BannerKind::Info,
        BannerKind::Success,
        BannerKind::Warning,
        BannerKind::Error,
    ];

    const fn index(self) -> usize {
        match self {
            BannerKind::Neutral => 0,
            BannerKind::Info => 1,
            BannerKind::Success => 2,
            BannerKind::Warning => 3,
            BannerKind::Error => 4,
        }
    }
}

/// The colours of one [`BannerKind`] in one scheme and accent. The fill is an
/// opaque, soft, low-chroma tint of the kind's hue (a hint of the hue over the
/// surface), so the notice reads over any content it floats on without
/// shouting. The ink (text and the dismiss glyph, and the label of an action
/// button) is the same hue moved in lightness: darker than the fill on a light
/// scheme, lighter on a dark one, until it reaches AAA (7:1) on the fill. The
/// `glyph` is the hue itself at 3:1 on the fill: only the leading kind icon
/// uses it, so the saturated colour is the icon and nothing else. The edge is
/// a very faint line, the ink at low alpha over the fill, the same for every
/// kind, never a coloured outline. An action button has no colour of its own:
/// it is quiet, the ink on the fill with the hover and press layers over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoticePalette {
    pub fill: Color,
    pub ink: Color,
    pub glyph: Color,
    pub edge: Color,
}

/// The lightness of the tinted fill, how much of the hue's chroma it keeps
/// and its chroma ceiling (OKLab), on a light and on a dark scheme.
const NOTICE_FILL_LIGHT: (f32, f32, f32) = (0.965, 0.20, 0.035);
const NOTICE_FILL_DARK: (f32, f32, f32) = (0.27, 0.20, 0.045);
/// The most chroma the ink seed keeps, so a saturated hue stays readable.
const NOTICE_INK_CHROMA_MAX: f32 = 0.13;
/// The opacity of the ink in a notice's faint edge. At 0.12 the dark scheme's edge was
/// 1.35 to 1.43 times the fill's luminance; BR-07 asks for a soft one, at most 1.3, and
/// `scripts/pixel-check.py` measures it on the rendered notice.
const NOTICE_EDGE_ALPHA: f32 = 0.07;

/// The palettes of every kind, indexed by [`BannerKind::index`]: `hues` are the
/// accent, success, warning and danger fills.
fn notice_palettes(
    dark: bool,
    hues: [Color; 4],
    floating: Color,
    on_floating: Color,
    p: &Palette,
) -> [NoticePalette; 5] {
    use crate::contrast::Oklch;
    let (fill_l, keep, max) = if dark {
        NOTICE_FILL_DARK
    } else {
        NOTICE_FILL_LIGHT
    };
    let tinted = |hue: Color| {
        let h = Oklch::from_colour(hue);
        let fill = Oklch {
            l: fill_l,
            c: (h.c * keep).min(max),
            h: h.h,
        }
        .to_colour();
        let seed = Oklch {
            l: if dark { 0.88 } else { 0.42 },
            c: h.c.min(NOTICE_INK_CHROMA_MAX),
            h: h.h,
        }
        .to_colour();
        // The ink reads on the fill, and under increase contrast on the fill
        // under the (stronger) hover and press layers of its action button.
        let grounds = if p.high_contrast {
            vec![fill, composite(p.hover, fill), composite(p.pressed, fill)]
        } else {
            vec![fill]
        };
        let ink = ensure_contrast(seed, &grounds, AAA_TEXT);
        let glyph = ensure_contrast(hue, &[fill], AA_LARGE);
        let edge = composite(ink.with_af32(NOTICE_EDGE_ALPHA), fill);
        NoticePalette {
            fill,
            ink,
            glyph,
            edge,
        }
    };
    let [info, success, warning, error] = hues.map(tinted);
    let neutral = NoticePalette {
        fill: floating,
        ink: on_floating,
        glyph: on_floating,
        edge: composite(on_floating.with_af32(NOTICE_EDGE_ALPHA), floating),
    };
    [neutral, info, success, warning, error]
}

/// The ink for text and icons on `fill`, holding at rest and under the hover,
/// press and selection layers of the scheme.
fn on_fill(fill: Color, p: &Palette) -> Color {
    on_colour_over(&fill_states(fill, p))
}

/// A filled surface at rest and under the hover, press and selection layers.
fn fill_states(fill: Color, p: &Palette) -> [Color; 4] {
    [
        fill,
        composite(p.hover, fill),
        composite(p.pressed, fill),
        composite(p.selection, fill),
    ]
}

/// The most the lightness of a fill moves to make its ink reach AA.
const FILL_NUDGE_MAX: f32 = 0.12;
/// The most it moves under increase contrast, where the ink must reach AAA:
/// a light scheme's mid-tone accent becomes a deep one under white ink.
const FILL_NUDGE_MAX_HIGH: f32 = 0.40;
const FILL_NUDGE_STEP: f32 = 0.004;

/// `fill` as it is drawn: unchanged when its on-colour reaches AA in every
/// state, else moved the least in lightness (lighter for dark ink, darker for
/// light ink) that makes it so while it still shows 3:1 on every layer.
fn fit_fill(fill: Color, p: &Palette) -> Color {
    let layers = p.layers();
    let reads = |candidate: Color| {
        let states = fill_states(candidate, p);
        crate::contrast::worst_ratio(on_colour_over(&states), &states) >= p.text_min()
            && crate::contrast::worst_ratio(candidate, &layers) >= AA_LARGE
    };
    if reads(fill) {
        return fill;
    }
    let base = crate::contrast::Oklch::from_colour(fill);
    let mut step = FILL_NUDGE_STEP;
    let max = if p.high_contrast {
        FILL_NUDGE_MAX_HIGH
    } else {
        FILL_NUDGE_MAX
    };
    while step <= max {
        for direction in [-1.0, 1.0] {
            let candidate = crate::contrast::Oklch {
                l: base.l + direction * step,
                ..base
            }
            .to_colour();
            if reads(candidate) {
                return candidate;
            }
        }
        step += FILL_NUDGE_STEP;
    }
    fill
}

/// How far apart (OKLCH hue, degrees) the accent and danger fills must be for
/// a filled destructive button to read as different from the primary one.
pub(crate) const DANGER_HUE_SEPARATION: f32 = 25.0;

/// Whether the accent fill is close enough to the danger fill in hue that a
/// destructive button must not be a plain danger fill. Both fills are
/// saturated here (a grey accent such as slate has no hue to clash).
pub(crate) fn danger_near_accent(accent: Color, danger: Color) -> bool {
    use crate::contrast::Oklch;
    let (a, d) = (Oklch::from_colour(accent), Oklch::from_colour(danger));
    if a.c < 0.05 {
        return false;
    }
    let gap = (a.h - d.h).rem_euclid(360.0);
    gap.min(360.0 - gap) < DANGER_HUE_SEPARATION
}

/// `colour` at `alpha` over the card, then moved in lightness until the
/// scheme's text reads on it at AA: the fill behind a search hit.
fn highlight(colour: Color, alpha: f32, p: &Palette) -> Color {
    let fill = composite(colour.with_af32(alpha), p.card);
    ensure_contrast(fill, &[p.text, p.syntax_text], p.text_min())
}

/// A ring colour that shows on every layer and on the raised fill.
fn ring_colour(colour: Color, p: &Palette) -> Color {
    let mut surfaces = p.layers().to_vec();
    surfaces.push(p.raised);
    ensure_contrast(colour, &surfaces, p.edge_min())
}

/// `colour` as text: moved in lightness until it reads at AA on every layer
/// of the scheme and on its own 16% tint over a card and a control, which is
/// where badges and banners set it.
fn text_ink(colour: Color, p: &Palette) -> Color {
    text_ink_also(colour, p, &[])
}

/// [`text_ink`], held on `also` as well: surfaces only this ink is drawn on.
fn text_ink_also(colour: Color, p: &Palette, also: &[Color]) -> Color {
    let tint = |under: Color| composite(colour.with_af32(0.18), under);
    let mut surfaces = vec![
        p.content,
        p.sidebar,
        p.card,
        p.control,
        p.raised,
        p.popup,
        tint(p.card),
        tint(p.control),
        tint(p.content),
        tint(p.popup),
    ];
    // Increase contrast holds a link at 7:1 under the hover, press and
    // selection layers too.
    if p.high_contrast {
        surfaces.extend(p.grounds());
    }
    surfaces.extend_from_slice(also);
    ensure_contrast(colour, &surfaces, p.text_min())
}

/// The surface and ink colours of one colour scheme.
pub(crate) struct Palette {
    /// Page content and the header bar: the base layer.
    pub(crate) content: Color,
    /// Sidebar, one step off the content.
    pub(crate) sidebar: Color,
    /// The recess behind a viewer's content: one step darker than the content.
    pub(crate) recess: Color,
    /// The tab strip: a third tone, off both the content and the sidebar.
    pub(crate) strip: Color,
    /// Group cards on a page.
    pub(crate) card: Color,
    /// Buttons, fields and dropdowns sitting on a card.
    pub(crate) control: Color,
    pub(crate) raised: Color,
    /// Dialogs, popovers and menus: the topmost opaque layer, the
    /// `Tokens::popover` surface.
    pub(crate) popup: Color,
    pub(crate) separator: Color,
    pub(crate) hover: Color,
    pub(crate) pressed: Color,
    pub(crate) selection: Color,
    pub(crate) border: Color,
    pub(crate) outline: Color,
    pub(crate) text: Color,
    pub(crate) muted: Color,
    pub(crate) success: Color,
    pub(crate) warning: Color,
    pub(crate) danger: Color,
    pub(crate) syntax_tag: Color,
    pub(crate) syntax_attr: Color,
    pub(crate) syntax_value: Color,
    pub(crate) syntax_text: Color,
    pub(crate) syntax_comment: Color,
    /// Derived for increase contrast: text holds 7:1 and edges 4.5:1.
    pub(crate) high_contrast: bool,
}

impl Palette {
    /// The least ratio text reaches on every ground: AA, or AAA (7:1) under
    /// increase contrast.
    fn text_min(&self) -> f32 {
        if self.high_contrast {
            AAA_TEXT
        } else {
            AA_TEXT
        }
    }

    /// The least ratio control edges and the focus ring reach on every
    /// layer: 3:1 (WCAG 1.4.11), or 4.5:1 under increase contrast.
    fn edge_min(&self) -> f32 {
        if self.high_contrast {
            AA_TEXT
        } else {
            AA_LARGE
        }
    }

    /// This palette for increase contrast, after Apple's and GNOME's
    /// high-contrast styles: the text at full strength, secondary text and the
    /// code face pushed to 7:1, separators and control edges that are seen at
    /// a glance, and stronger hover, press and selection layers. The surface
    /// greys and the hues stay, so the window is still the same window.
    ///
    /// White text reaches 7:1 only on a ground darker than about 9 %
    /// luminance, so the dark scheme's layers step down a little and its
    /// raised fill most; the light scheme's greys stay.
    fn high_contrast(self, dark: bool) -> Self {
        let (ink, overlay) = if dark { (1.0, 1.0) } else { (0.0, 0.0) };
        let layers = if dark {
            Self {
                content: hex(0x1a1a1d),
                recess: hex(0x111113),
                strip: hex(0x111113),
                sidebar: hex(0x242428),
                card: hex(0x2a2a2e),
                control: hex(0x36363a),
                raised: hex(0x3e3e42),
                popup: hex(0x303034),
                ..self
            }
        } else {
            self
        };
        Self {
            text: rgba(ink, ink, ink, 1.0),
            muted: if dark { hex(0xdcdce0) } else { hex(0x3a3a3f) },
            separator: rgba(overlay, overlay, overlay, if dark { 0.42 } else { 0.40 }),
            outline: if dark { hex(0xb4b4ba) } else { hex(0x55555b) },
            hover: rgba(overlay, overlay, overlay, 0.08),
            pressed: rgba(overlay, overlay, overlay, if dark { 0.12 } else { 0.14 }),
            selection: rgba(overlay, overlay, overlay, if dark { 0.12 } else { 0.14 }),
            high_contrast: true,
            ..layers
        }
    }

    /// The opaque layers a control or text can sit on.
    fn layers(&self) -> [Color; 6] {
        [
            self.content,
            self.sidebar,
            self.strip,
            self.card,
            self.control,
            self.popup,
        ]
    }

    /// The layers and each of them under the hover, press and selection
    /// layers, which is every ground ordinary text sits on.
    fn grounds(&self) -> Vec<Color> {
        let mut layers = self.layers().to_vec();
        layers.push(self.raised);
        let mut grounds = layers.clone();
        for layer in layers {
            for state in [self.hover, self.pressed, self.selection] {
                grounds.push(composite(state, layer));
            }
        }
        grounds
    }

    /// Ink that must read on every ground: secondary text and the code face.
    fn readable(&self, ink: Color) -> Color {
        let grounds = self.grounds();
        let target = self.text_min();
        if ink.a() == 255 {
            return ensure_contrast(ink, &grounds, target);
        }
        // A translucent ink gains opacity until it reads on every ground.
        (ink.a()..=255)
            .map(|alpha| Color::from((ink.r(), ink.g(), ink.b(), alpha)))
            .find(|candidate| crate::contrast::worst_ratio(*candidate, &grounds) >= target)
            .unwrap_or_else(|| {
                ensure_contrast(
                    Color::from((ink.r(), ink.g(), ink.b(), 255u8)),
                    &grounds,
                    target,
                )
            })
    }

    pub(crate) fn dark() -> Self {
        Self {
            content: hex(0x222226),
            recess: hex(0x18181b),
            strip: hex(0x18181b),
            sidebar: hex(0x2e2e32),
            card: hex(0x343438),
            control: hex(0x424246),
            raised: hex(0x5a5a5f),
            popup: hex(0x3a3a3e),
            separator: rgba(1.0, 1.0, 1.0, 0.08),
            hover: rgba(1.0, 1.0, 1.0, 0.06),
            pressed: rgba(1.0, 1.0, 1.0, 0.10),
            selection: rgba(1.0, 1.0, 1.0, 0.10),
            border: rgba(1.0, 1.0, 1.0, 1.0),
            outline: hex(0x8c8c92),
            text: rgba(0.980, 0.980, 0.980, 0.98),
            muted: rgba(1.0, 1.0, 1.0, 0.69),
            success: hex(0x8ff0a4),
            warning: hex(0xf9f06b),
            danger: hex(0xff7b63),
            syntax_tag: hex(0x8ec6ff),
            syntax_attr: hex(0xf9cb8f),
            syntax_value: hex(0x8fe2a4),
            syntax_text: hex(0xf0f0f2),
            syntax_comment: hex(0x8a8a92),
            high_contrast: false,
        }
    }

    pub(crate) fn light() -> Self {
        Self {
            content: hex(0xfafafb),
            sidebar: hex(0xebebed),
            recess: hex(0xebebed),
            strip: hex(0xdcdce0),
            card: hex(0xffffff),
            control: hex(0xf1f1f3),
            raised: hex(0xffffff),
            popup: hex(0xffffff),
            separator: rgba(0.0, 0.0, 0.0, 0.10),
            hover: rgba(0.0, 0.0, 0.0, 0.05),
            pressed: rgba(0.0, 0.0, 0.0, 0.08),
            selection: rgba(0.0, 0.0, 0.0, 0.08),
            border: rgba(0.0, 0.0, 0.0, 1.0),
            outline: hex(0x8c8c92),
            text: hex(0x2e2e32),
            muted: hex(0x6b6b70),
            success: hex(0x26a269),
            warning: hex(0xcd9309),
            danger: hex(0xc01c28),
            syntax_tag: hex(0x1f5fa8),
            syntax_attr: hex(0x9a5a00),
            syntax_value: hex(0x1d7a3a),
            syntax_text: hex(0x2e2e32),
            syntax_comment: hex(0x7a7a80),
            high_contrast: false,
        }
    }
}

/// An opaque colour from a 0xRRGGBB value.
fn hex(value: u32) -> Color {
    let channel = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
    rgba(channel(16), channel(8), channel(0), 1.0)
}

/// Reads `BINGUX_REDUCED_MOTION=1` from the environment.
pub fn reduced_motion_from_env() -> bool {
    std::env::var("BINGUX_REDUCED_MOTION").is_ok_and(|value| value == "1")
}

/// Accent name normalised to a known entry, falling back to the default.
pub fn normalise_accent(raw: &str) -> &'static str {
    let trimmed = raw.trim().trim_matches('\'');
    ACCENTS
        .iter()
        .find(|(name, _)| *name == trimmed)
        .map(|(name, _)| *name)
        .unwrap_or(DEFAULT_ACCENT)
}

/// The accent a name or a gsettings value (`'teal'`) means, `None` for a name
/// that is not one of [`accent_names`]. [`normalise_accent`] with no default,
/// for a source that has no opinion when it names nothing.
pub fn accent_named(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim().trim_matches('\'').trim_matches('"');
    ACCENTS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(trimmed))
        .map(|(name, _)| *name)
}

/// The accent whose colour is nearest to an sRGB colour (channels 0..1), for a
/// desktop that publishes its accent as a colour (the Settings portal does).
pub fn nearest_accent(red: f32, green: f32, blue: f32) -> &'static str {
    let distance = |rgb: &[f32; 3]| {
        (rgb[0] - red).powi(2) + (rgb[1] - green).powi(2) + (rgb[2] - blue).powi(2)
    };
    ACCENTS
        .iter()
        .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
        .map(|(name, _)| *name)
        .unwrap_or(DEFAULT_ACCENT)
}

/// Reads one GNOME interface key with `gsettings`, returning its raw text.
/// Returns `None` when gsettings is missing or the key cannot be read.
pub fn read_gsettings(key: &str) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Settles the appearance from every source, strongest first (the environment,
/// the portal, `bingux.toml`, GTK's settings files, gsettings: see
/// `crate::platform::appearance`) and builds tokens. Blocks: call it off the UI
/// thread.
pub fn load_tokens() -> Tokens {
    tokens_for(&crate::platform::appearance::current())
}

/// The tokens of a settled appearance: the one place an `Appearance` becomes
/// `Tokens`. The accessibility preferences it carries are put in force first,
/// because `Tokens::new` and every text measurement read them from
/// [`crate::access`]. Reduce transparency has no appearance source yet, so the
/// value already in force (its environment pin) is kept.
fn tokens_for(appearance: &crate::platform::appearance::Appearance) -> Tokens {
    let current = crate::access::Access::current();
    crate::access::set(crate::access::Access {
        reduced_motion: appearance.reduced_motion,
        high_contrast: appearance.high_contrast,
        reduce_transparency: current.reduce_transparency,
        text_scale: appearance.text_scale,
    });
    Tokens::new(
        appearance.accent,
        appearance.scheme,
        appearance.reduced_motion,
    )
}

/// Tokens shown until the sources have been read on the task pool: the
/// environment's pins and the defaults (the shell's own, dark and blue). A
/// pinned scheme applies from the first frame, so a capture is not dark until
/// the read lands and then recoloured.
fn startup_tokens() -> Tokens {
    tokens_for(&crate::platform::appearance::startup())
}

/// Pool job for [`provide_tokens`]: reads every appearance source.
fn load_settings_tokens(_: ()) -> Result<Tokens, String> {
    Ok(load_tokens())
}

/// Shared, live palette for the whole window. Pages that change the accent
/// or colour scheme write to it; every component reads it through
/// `crate::ui::use_tokens`.
#[derive(Clone, Copy, PartialEq)]
pub struct SharedTokens(pub State<Tokens>);

/// Loads the tokens, provides them as root context, bridges them into
/// Freya's component theme and follows live accent changes. Call once in
/// the window root's `render`; it uses hooks. Returns the current tokens.
pub fn provide_tokens() -> Tokens {
    let tokens = use_hook(|| SharedTokens(State::create(startup_tokens())));
    use_hook(move || watch_appearance(tokens.0));
    let loaded = use_resource((), load_settings_tokens);
    let mut shared = tokens.0;
    use_side_effect(move || {
        loaded.with(|resource| {
            if let Some(next) = resource.value() {
                shared.set_if_modified(*next);
            }
        });
    });
    use_provide_root_context(|| tokens);
    bridge_tokens(tokens)
}

/// Bridges `tokens` into Freya's component theme and returns the current tokens: what
/// [`provide_tokens`] does once the tokens exist. A host that gives the tokens to the root itself
/// (`embed`) calls it in its root component.
pub(crate) fn bridge_tokens(tokens: SharedTokens) -> Tokens {
    let current = *tokens.0.read();
    let mut theme_state = use_init_theme(|| freya_theme(&current));
    use_side_effect(move || {
        let tokens = *tokens.0.read();
        theme_state.set(freya_theme(&tokens));
    });
    current
}

/// Content that keeps one colour scheme whatever the window's: the controls
/// over a film or a photo are dark, as QuickTime's are, in a light window
/// too. Everything below reads the window's accent, contrast and motion in
/// `scheme` and follows them as they change. Popups opened from inside
/// (menus are windows of their own) keep the window's scheme.
///
/// ```ignore
/// scheme_scope(Scheme::PreferDark, player_controls).fill()
/// ```
pub fn scheme_scope(scheme: Scheme, child: impl Into<Element>) -> SchemeScope {
    SchemeScope {
        scheme,
        child: child.into(),
        fill: false,
    }
}

/// See [`scheme_scope`].
#[derive(PartialEq)]
pub struct SchemeScope {
    scheme: Scheme,
    child: Element,
    fill: bool,
}

impl SchemeScope {
    /// The scope's box fills its parent. Without it the box is the size of
    /// its child.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

impl Component for SchemeScope {
    fn render(&self) -> impl IntoElement {
        let window = use_consume::<SharedTokens>();
        let scheme = self.scheme;
        let rescheme =
            move |tokens: Tokens| Tokens::new(tokens.accent_name, scheme, tokens.reduced_motion);
        let mut own = use_hook(|| State::create(rescheme(*window.0.peek())));
        use_side_effect(move || {
            own.set_if_modified(rescheme(*window.0.read()));
        });
        use_provide_context(|| SharedTokens(own));
        rect()
            .maybe(self.fill, |scope| scope.expanded())
            .child(self.child.clone())
    }
}

/// Builds Freya's component theme from the tokens so built-in controls
/// (switches, sliders, selects, inputs) use the Bingux palette.
pub fn freya_theme(tokens: &Tokens) -> Theme {
    let dark = tokens.scheme.is_dark();
    let mut theme = if dark { dark_theme() } else { light_theme() };
    let accent = tokens.accent;
    theme.colors = ColorsSheet {
        primary: accent,
        secondary: Color::lerp(accent, Color::WHITE, 0.35),
        tertiary: Color::lerp(accent, Color::BLACK, 0.23),
        success: tokens.success,
        warning: tokens.warning,
        error: tokens.danger,
        info: accent,
        background: tokens.bg,
        surface_primary: tokens.card,
        surface_secondary: tokens.control,
        surface_tertiary: tokens.sidebar,
        surface_inverse: rgba(0.78, 0.78, 0.78, 1.0),
        surface_inverse_secondary: rgba(0.85, 0.85, 0.85, 1.0),
        surface_inverse_tertiary: rgba(0.92, 0.92, 0.92, 1.0),
        border: tokens.outline,
        border_focus: accent,
        border_disabled: tokens.outline.with_a(120),
        text_primary: tokens.text,
        text_secondary: tokens.muted,
        text_placeholder: tokens.muted.with_a(170),
        text_inverse: if dark {
            rgba(0.08, 0.08, 0.08, 1.0)
        } else {
            rgba(1.0, 1.0, 1.0, 1.0)
        },
        text_highlight: accent,
        focus: accent,
        active: tokens.pressed,
        disabled: rgba(0.2, 0.2, 0.2, 1.0),
        overlay: Color::from_af32rgb(0.2, 255, 255, 255),
        shadow: Color::from_af32rgb(0.6, 0, 0, 0),
    };
    // Freya's own tooltips (icon buttons, the busy spinner) take the same dark
    // bubble as Bingux's tooltip_icon, not the sidebar colour Freya uses.
    theme.set(
        "tooltip",
        TooltipThemePreference {
            background: Preference::Specific(tokens.floating),
            color: Preference::Reference("text_primary"),
            border_fill: Preference::Specific(tokens.floating_outline),
            font_size: Preference::Specific(crate::typography::CAPTION.size.px()),
        },
    );
    theme
}

/// Follows the appearance sources (`crate::platform::appearance::watch`) and
/// updates the shared tokens when the accent, scheme, motion or another
/// appearance value changes elsewhere: in the portal's Settings, in the
/// shell's Control Centre, in `bingux.toml`. Where there is no portal it
/// follows `gsettings monitor` instead.
///
/// The listeners run for as long as the returned guard lives, and each one
/// sleeps until something changes. A source that is missing leaves the tokens
/// unchanged. Keep the guard in a hook so it drops with the window. Nothing is
/// started in a test or a capture (see `platform::appearance::watch`).
pub fn watch_appearance(mut tokens: State<Tokens>) -> crate::platform::appearance::Watch {
    use crate::task::{Feed, spawn_blocking};
    use std::sync::Arc;

    let feed = Arc::new(Feed::<()>::default());
    let notify = Arc::clone(&feed);
    let guard = crate::platform::appearance::watch(move || notify.push(()));
    // The task sleeps until a listener says something: no timer runs while the
    // appearance does not change. A burst of changes (a theme switch writes a
    // dozen keys) is one read: the rest of the burst is dropped before the
    // read, and a change that lands during the read is read after it.
    spawn(async move {
        while feed.next().await.is_some() {
            feed.clear();
            let next = spawn_blocking(load_tokens).await;
            tokens.set_if_modified(next);
        }
    });
    guard
}

/// The interface font, read once. It is `appearance.font_family` from
/// `bingux.toml`. When that is empty the family is Adwaita Sans, the shell's
/// own font, or the fontconfig default sans-serif when Adwaita Sans is not
/// installed. GNOME's font setting is not consulted.
pub fn font_family() -> &'static str {
    static FAMILY: crate::computed::Computed<String> = crate::computed::Computed::new();
    FAMILY.get_or_compute(|| {
        let configured = crate::platform::appearance::configured_font_family();
        configured.unwrap_or_else(|| {
            if has_font_files(DEFAULT_FONT_FAMILY) {
                return DEFAULT_FONT_FAMILY.to_string();
            }
            std::process::Command::new("fc-match")
                .args(["-f", "%{family}", "sans-serif"])
                .output()
                .ok()
                .and_then(|output| {
                    let text = String::from_utf8_lossy(&output.stdout).into_owned();
                    text.split(',').next().map(|name| name.trim().to_string())
                })
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string())
        })
    })
}

/// The paths of the interface font's files, asked of fontconfig once for the whole process: `fc-list` is not run again for each
/// core of each thread. Only files that can be opened are listed, so an empty list means the family has no file to draw from.
pub(crate) fn interface_font_paths() -> &'static [String] {
    static PATHS: crate::computed::Computed<Vec<String>> = crate::computed::Computed::new();
    PATHS.get_or_compute(|| {
        crate::computed::diagnostic_pause();
        let family = font_family();
        pick_font_files(&fontconfig_listing(family), family, 4)
            .into_iter()
            .filter(|file| std::fs::File::open(file).is_ok())
            .map(str::to_owned)
            .collect()
    })
}

/// What the files of [`interface_font_paths`] hold, read now. Nothing keeps it: a caller that needs the bytes for more than a
/// moment maps the file instead (the text engine does, see `embed::core::interface_faces`), because every plugin library of the
/// compositor's process has its own copy of this crate, and a copy of the font read into memory is paid for once for each.
pub(crate) fn interface_font_bytes() -> Vec<Vec<u8>> {
    interface_font_paths()
        .iter()
        .filter_map(|file| std::fs::read(file).ok())
        .collect()
}

/// The families a label tries after the ones its own style names: the interface font when its files are loaded (the hosts
/// register it as the default so every weight is a real instance, see [`with_font`]), else the system defaults of Freya.
/// What a label draws with and what [`crate::controls::path_label::text_width`] measures with, so a measurement never
/// asks the system for a family the label does not use.
pub(crate) fn fallback_families() -> Vec<std::borrow::Cow<'static, str>> {
    if interface_font_paths().is_empty() {
        freya_core::style::default_fonts::default_fonts()
    } else {
        vec![std::borrow::Cow::Borrowed(font_family())]
    }
}

/// What `fc-list` says of `family`, one line for each face (`file`, `family`, `style`, `slant` and `weight`, tab separated): asked once
/// for each family in the process. Each ask is a child process that makes fontconfig read its configuration and font caches, and
/// with a cold disk or a stale cache that is the part of finding the interface font that takes as long as the machine takes, so it
/// is not made again to read the same answer for another purpose. Asked outside the lock: a thread that finds the answer unmade
/// asks too, and the first to finish is the one everyone reads.
fn fontconfig_listing(family: &str) -> std::sync::Arc<str> {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};
    static LISTINGS: LazyLock<Mutex<HashMap<String, Arc<str>>>> = LazyLock::new(Mutex::default);
    if let Some(known) = LISTINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(family)
    {
        return Arc::clone(known);
    }
    let listing: Arc<str> = std::process::Command::new("fc-list")
        .args([
            "-f",
            "%{file}\t%{family}\t%{style}\t%{slant}\t%{weight}\n",
            family,
        ])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into())
        .unwrap_or_default();
    Arc::clone(
        LISTINGS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(family.to_owned())
            .or_insert(listing),
    )
}

/// Whether fontconfig has a font file for `family` that [`font_files`] would read: the same answer without reading it.
pub(crate) fn has_font_files(family: &str) -> bool {
    pick_font_files(&fontconfig_listing(family), family, 1)
        .into_iter()
        .any(|file| std::path::Path::new(file).is_file())
}

/// The font files fontconfig has for `family`, upright faces only, at most
/// `limit` of them: regular weight first, then bold, then the rest by
/// distance from regular. Only files whose family really is `family` are
/// kept, so a missing family gives an empty list instead of a substitute.
pub fn font_files(family: &str, limit: usize) -> Vec<Vec<u8>> {
    pick_font_files(&fontconfig_listing(family), family, limit)
        .into_iter()
        .filter_map(|file| std::fs::read(file).ok())
        .collect()
}

/// Fontconfig's weight scale: Regular is 80, Bold is 200.
const FC_WEIGHT_REGULAR: i32 = 80;
const FC_WEIGHT_BOLD: i32 = 200;

/// How far a weight is from what the interface wants, best first: regular,
/// then bold, then anything else by distance from regular. A variable font
/// reports a range (`[50 200]`); it ranks as regular when it covers it.
fn weight_rank(weight: &str) -> i32 {
    let numbers: Vec<i32> = weight
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter_map(|part| part.parse::<f32>().ok())
        .map(|value| value as i32)
        .collect();
    let (low, high) = match numbers.as_slice() {
        [] => return i32::MAX,
        [one] => (*one, *one),
        [low, .., high] => (*low, *high),
    };
    if low <= FC_WEIGHT_REGULAR && FC_WEIGHT_REGULAR <= high {
        return 0;
    }
    if low <= FC_WEIGHT_BOLD && FC_WEIGHT_BOLD <= high {
        return 1;
    }
    2 + (low - FC_WEIGHT_REGULAR)
        .abs()
        .min((high - FC_WEIGHT_REGULAR).abs())
}

/// Chooses the files from `fc-list` output of `file\tfamily\tstyle\tslant\tweight`
/// lines. A file listed several times (the named instances of a variable
/// font) ranks by its best entry.
fn pick_font_files<'a>(listing: &'a str, family: &str, limit: usize) -> Vec<&'a str> {
    let mut ranked: Vec<(i32, &str)> = Vec::new();
    for line in listing.lines() {
        let mut fields = line.splitn(5, '\t');
        let (Some(file), Some(names), Some(style), Some(slant), Some(weight)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if !names
            .split(',')
            .any(|name| name.trim().eq_ignore_ascii_case(family))
        {
            continue;
        }
        // Upright faces only. Registered under one family name, an italic
        // file can win the lookup and set every line in italics.
        if slant.trim() != "0"
            || style.to_ascii_lowercase().contains("italic")
            || file.to_ascii_lowercase().contains("italic")
        {
            continue;
        }
        let rank = weight_rank(weight);
        match ranked.iter_mut().find(|(_, seen)| *seen == file) {
            Some(entry) => entry.0 = entry.0.min(rank),
            None => ranked.push((rank, file)),
        }
    }
    ranked.sort();
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, file)| file)
        .collect()
}

/// Registers the interface font with Freya from its font files.
///
/// Many system fonts, Adwaita Sans and Cantarell among them, are variable.
/// Freya picks the weight axis only for fonts it loads itself. For a system
/// font the text engine asks for Bold, gets the Regular instance and fakes
/// the weight by smearing the outlines, which looks heavy and blotchy.
/// Loading the files gives real instances for every weight. When the family
/// has no file, Freya falls back to its own system lookup by name.
#[cfg(feature = "winit")]
pub(crate) fn with_font(config: LaunchConfig) -> LaunchConfig {
    let family = font_family();
    let mut config = config;
    let mut found = false;
    for bytes in interface_font_bytes() {
        config = config.with_font(family, bytes);
        found = true;
    }
    if found {
        config.with_default_font(family)
    } else {
        config
    }
}

#[cfg(test)]
mod font_file_tests {
    use super::pick_font_files;

    /// Noto Sans as fontconfig lists it: name order puts Black first and
    /// Bold before Regular.
    const NOTO: &str = "\
/f/NotoSans-Black.ttf\tNoto Sans,Noto Sans Black\tBlack\t0\t210
/f/NotoSans-Bold.ttf\tNoto Sans\tBold\t0\t200
/f/NotoSans-BoldItalic.ttf\tNoto Sans\tBold Italic\t100\t200
/f/NotoSans-Italic.ttf\tNoto Sans\tItalic\t100\t80
/f/NotoSans-Light.ttf\tNoto Sans,Noto Sans Light\tLight\t0\t50
/f/NotoSans-Regular.ttf\tNoto Sans\tRegular\t0\t80
/f/NotoSerif-Regular.ttf\tNoto Serif\tRegular\t0\t80
";

    #[test]
    fn regular_then_bold_not_name_order() {
        assert_eq!(
            pick_font_files(NOTO, "Noto Sans", 2),
            ["/f/NotoSans-Regular.ttf", "/f/NotoSans-Bold.ttf"]
        );
        assert_eq!(
            pick_font_files(NOTO, "Noto Sans", 1),
            ["/f/NotoSans-Regular.ttf"]
        );
    }

    #[test]
    fn italic_and_other_families_are_dropped() {
        let all = pick_font_files(NOTO, "noto sans", 10);
        assert_eq!(all.len(), 4);
        assert_eq!(all[2], "/f/NotoSans-Light.ttf");
        assert_eq!(all[3], "/f/NotoSans-Black.ttf");
    }

    #[test]
    fn variable_font_covering_regular_ranks_first() {
        let listing = "\
/f/A-Bold.ttf\tA\tBold\t0\t200
/f/A-Var.ttf\tA\tVariable\t0\t[50 200]
/f/A-Var.ttf\tA\tRegular\t0\t80
";
        assert_eq!(
            pick_font_files(listing, "A", 4),
            ["/f/A-Var.ttf", "/f/A-Bold.ttf"]
        );
    }
}
