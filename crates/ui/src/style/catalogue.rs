//! The token catalogue: every token by name, in order, with the reverse
//! lookups a tool needs.
//!
//! Styling code names tokens in source (`gap(S3)`, `rounded(Radius::Card)`).
//! A tool that works on a running UI, such as the inspector, goes the other
//! way: it has a resolved number or colour and must say which token it is, and
//! it offers the set of tokens to pick from. Both need one list of names, kept
//! beside the tokens so a new token is added in one place.
//!
//! Lookups take the [`SizeClass`] the value was resolved at, because a size
//! token has a regular and a compact value and the window being inspected may
//! not be at the inspector's own density.

use freya::prelude::{Color, FontWeight};

use super::*;
use crate::theme::{BannerKind, Tokens};
use crate::typography::{
    BADGE, BODY, CAPTION, CODE, EMPHASIS, EVENT_TITLE, HEADING, HERO, LINK, NUMERIC, OVERLINE,
    PAGE_TITLE, SECTION, TITLE, TextStyle, VALUE,
};

/// The space steps, in order.
pub const SPACES: &[(&str, Space)] = &[
    ("S0", S0),
    ("S0_5", S0_5),
    ("S1", S1),
    ("S2", S2),
    ("S3", S3),
    ("S4", S4),
    ("S5", S5),
    ("S6", S6),
    ("S7", S7),
    ("S8", S8),
    ("S10", S10),
    ("S12", S12),
];

/// The corner radii. `Window` is left out: it equals `Control` in value and is
/// only the shell's own frame.
pub const RADII: &[(&str, Radius)] = &[
    ("Mark", Radius::Mark),
    ("Inner", Radius::Inner),
    ("Control", Radius::Control),
    ("Tab", Radius::Tab),
    ("Card", Radius::Card),
    ("Overlay", Radius::Overlay),
    ("Tile", Radius::Tile),
    ("Pill", Radius::Pill),
    ("Bar", Radius::Bar),
    ("Segment", Radius::Segment),
    ("Rail", Radius::Rail),
    ("Search", Radius::Search),
    ("Table", Radius::Table),
    ("Well", Radius::Well),
    ("Field", Radius::Field),
    ("Chip", Radius::Chip),
];

/// The box sizes, by name. Sorted by value at lookup time with [`dims`].
const DIMS: &[(&str, Dim)] = &[
    ("Hairline", Dim::Hairline),
    ("SafeBottom", Dim::SafeBottom),
    ("Indicator", Dim::Indicator),
    ("Ring", Dim::Ring),
    ("DashHeight", Dim::DashHeight),
    ("SpinnerMedium", Dim::SpinnerMedium),
    ("MarkStroke", Dim::MarkStroke),
    ("SignalBar", Dim::SignalBar),
    ("CalendarHour", Dim::CalendarHour),
    ("CalendarGutter", Dim::CalendarGutter),
    ("CalendarChip", Dim::CalendarChip),
    ("CalendarWeekNumber", Dim::CalendarWeekNumber),
    ("CalendarCellMin", Dim::CalendarCellMin),
    ("CalendarDot", Dim::CalendarDot),
    ("CalendarBar", Dim::CalendarBar),
    ("CaptureEdge", Dim::CaptureEdge),
    ("Dot", Dim::Dot),
    ("Track", Dim::Track),
    ("SliderTrack", Dim::SliderTrack),
    ("SliderTrackActive", Dim::SliderTrackActive),
    ("MenuSeparator", Dim::MenuSeparator),
    ("PickerPlane", Dim::PickerPlane),
    ("PickerKnob", Dim::PickerKnob),
    ("PickerHandle", Dim::PickerHandle),
    ("PickerSwatch", Dim::PickerSwatch),
    ("PickerWidth", Dim::PickerWidth),
    ("SliderTrackLarge", Dim::SliderTrackLarge),
    ("SliderThumbLarge", Dim::SliderThumbLarge),
    ("SliderValue", Dim::SliderValue),
    ("SwitchThumb", Dim::SwitchThumb),
    ("SwitchThumbPressed", Dim::SwitchThumbPressed),
    ("SliderThumb", Dim::SliderThumb),
    ("Swatch", Dim::Swatch),
    ("Check", Dim::Check),
    ("IconBox", Dim::IconBox),
    ("IconRow", Dim::IconRow),
    ("IconControl", Dim::IconControl),
    ("Box5", Dim::Box5),
    ("SwitchHeight", Dim::SwitchHeight),
    ("DenseControl", Dim::DenseControl),
    ("NavIcon", Dim::NavIcon),
    ("WindowControl", Dim::WindowControl),
    ("FlameRow", Dim::FlameRow),
    ("CodeRow", Dim::CodeRow),
    ("FlatField", Dim::FlatField),
    ("Dense", Dim::Dense),
    ("Box7", Dim::Box7),
    ("StepperHalf", Dim::StepperHalf),
    ("InlineButton", Dim::InlineButton),
    ("WindowControlTarget", Dim::WindowControlTarget),
    ("Control", Dim::Control),
    ("Box9", Dim::Box9),
    ("SwitchWidth", Dim::SwitchWidth),
    ("MenuItem", Dim::MenuItem),
    ("NavItem", Dim::NavItem),
    ("Button", Dim::Button),
    ("PreviewLine", Dim::PreviewLine),
    ("PreviewSidebar", Dim::PreviewSidebar),
    ("PreviewBar", Dim::PreviewBar),
    ("PreviewTitleBar", Dim::PreviewTitleBar),
    ("Box11", Dim::Box11),
    ("Header", Dim::Header),
    ("TitleBar", Dim::TitleBar),
    ("SpeakerButton", Dim::SpeakerButton),
    ("Row", Dim::Row),
    ("RowSubtitle", Dim::RowSubtitle),
    ("RowTall", Dim::RowTall),
    ("RowButton", Dim::RowButton),
    ("StripCell", Dim::StripCell),
    ("Timeline", Dim::Timeline),
    ("Box24", Dim::Box24),
    ("TabMin", Dim::TabMin),
    ("TabMax", Dim::TabMax),
    ("TabTitleMin", Dim::TabTitleMin),
    ("TabBar", Dim::TabBar),
    ("TabButton", Dim::TabButton),
    ("TabClose", Dim::TabClose),
    ("TextFade", Dim::TextFade),
    ("Label", Dim::Label),
    ("PropLabel", Dim::PropLabel),
    ("SkeletonTitle", Dim::SkeletonTitle),
    ("Chart", Dim::Chart),
    ("DenseField", Dim::DenseField),
    ("FieldColour", Dim::FieldColour),
    ("PreviewWidth", Dim::PreviewWidth),
    ("PreviewHeight", Dim::PreviewHeight),
    ("SkeletonValue", Dim::SkeletonValue),
    ("SkeletonLabel", Dim::SkeletonLabel),
    ("SkeletonLine", Dim::SkeletonLine),
    ("CaptionLine", Dim::CaptionLine),
    ("Field", Dim::Field),
    ("FieldApps", Dim::FieldApps),
    ("FieldMin", Dim::FieldMin),
    ("ArrangementHint", Dim::ArrangementHint),
    ("Menu", Dim::Menu),
    ("MenuWide", Dim::MenuWide),
    ("DropdownMenu", Dim::DropdownMenu),
    ("ArrangementHeight", Dim::ArrangementHeight),
    ("MenuList", Dim::MenuList),
    ("TabList", Dim::TabList),
    ("Sidebar", Dim::Sidebar),
    ("SpeakerRoom", Dim::SpeakerRoom),
    ("ArrangementWidth", Dim::ArrangementWidth),
    ("DropdownMax", Dim::DropdownMax),
    ("Dialog", Dim::Dialog),
    ("DialogMin", Dim::DialogMin),
    ("FieldWide", Dim::FieldWide),
    ("PreviewRow", Dim::PreviewRow),
    ("SpeakerPopupWidth", Dim::SpeakerPopupWidth),
    ("PopupWidth", Dim::PopupWidth),
    ("PopupNarrow", Dim::PopupNarrow),
    ("PopupHeight", Dim::PopupHeight),
    ("Page", Dim::Page),
    ("PagePhone", Dim::PagePhone),
    ("Box1", Dim::Box1),
    ("Box6", Dim::Box6),
    ("Box8", Dim::Box8),
    ("Box10", Dim::Box10),
    ("Box12", Dim::Box12),
    ("Box14", Dim::Box14),
    ("Box16", Dim::Box16),
    ("Box18", Dim::Box18),
    ("Box22", Dim::Box22),
    ("Box2", Dim::Box2),
    ("Box3", Dim::Box3),
    ("Box3_5", Dim::Box3_5),
    ("Box4", Dim::Box4),
    ("Box7_5", Dim::Box7_5),
    ("SegmentMin", Dim::SegmentMin),
    ("DeskTooltipMax", Dim::DeskTooltipMax),
    ("DeskPopup", Dim::DeskPopup),
    ("DeskNotification", Dim::DeskNotification),
    ("DeskOsd", Dim::DeskOsd),
    ("SearchInput", Dim::SearchInput),
    ("SearchResult", Dim::SearchResult),
    ("CalendarAgenda", Dim::CalendarAgenda),
];

/// The box sizes at `class`, smallest first, so a list of them reads as a
/// scale. Sizes of equal value keep the order they are written in, so the
/// first of a run is the one a reverse lookup names.
pub fn dims(class: SizeClass) -> Vec<(&'static str, Dim)> {
    let mut list = DIMS.to_vec();
    list.sort_by(|a, b| a.1.px_in(class).total_cmp(&b.1.px_in(class)));
    list
}

/// The colour tokens, in the order a reverse lookup tries them: the surfaces
/// first, so a colour two tokens share is named by the plainer one.
pub const PAINTS: &[(&str, Paint)] = &[
    ("Transparent", Paint::Transparent),
    ("Bg", Paint::Bg),
    ("Surface", Paint::Surface),
    ("Sidebar", Paint::Sidebar),
    ("Strip", Paint::Strip),
    ("Recess", Paint::Recess),
    ("Card", Paint::Card),
    ("Control", Paint::Control),
    ("Raised", Paint::Raised),
    ("Popover", Paint::Popover),
    ("Frosted", Paint::Frosted),
    ("Accent", Paint::Accent),
    ("FocusRing", Paint::FocusRing),
    ("ErrorRing", Paint::ErrorRing),
    ("ErrorHalo", Paint::ErrorHalo),
    ("AccentSoft", Paint::AccentSoft),
    ("OnAccent", Paint::OnAccent),
    ("OnDanger", Paint::OnDanger),
    ("OnSuccess", Paint::OnSuccess),
    ("OnWarning", Paint::OnWarning),
    ("OnFloating", Paint::OnFloating),
    ("Selection", Paint::Selection),
    ("Hover", Paint::Hover),
    ("Pressed", Paint::Pressed),
    ("Separator", Paint::Separator),
    ("Outline", Paint::Outline),
    ("Text", Paint::Text),
    ("Muted", Paint::Muted),
    ("MutedFaint", Paint::MutedFaint),
    ("Danger", Paint::Danger),
    ("DangerSoft", Paint::DangerSoft),
    ("Success", Paint::Success),
    ("Warning", Paint::Warning),
    ("Floating", Paint::Floating),
    ("FloatingOutline", Paint::FloatingOutline),
    ("Scrim", Paint::Scrim),
    ("Knob", Paint::Knob),
    ("Track", Paint::Track),
    (
        "NoticeFill(Neutral)",
        Paint::NoticeFill(BannerKind::Neutral),
    ),
    ("NoticeFill(Info)", Paint::NoticeFill(BannerKind::Info)),
    (
        "NoticeFill(Success)",
        Paint::NoticeFill(BannerKind::Success),
    ),
    (
        "NoticeFill(Warning)",
        Paint::NoticeFill(BannerKind::Warning),
    ),
    ("NoticeFill(Error)", Paint::NoticeFill(BannerKind::Error)),
    ("SyntaxTag", Paint::SyntaxTag),
    ("SyntaxAttr", Paint::SyntaxAttr),
    ("SyntaxValue", Paint::SyntaxValue),
    ("SyntaxText", Paint::SyntaxText),
    ("SyntaxComment", Paint::SyntaxComment),
    ("Desk(Bar)", Paint::Desk(DeskPaint::Bar)),
    ("Desk(Popup)", Paint::Desk(DeskPaint::Popup)),
    ("Desk(Overlay)", Paint::Desk(DeskPaint::Overlay)),
    ("Desk(Panel)", Paint::Desk(DeskPaint::Panel)),
    ("Desk(Background)", Paint::Desk(DeskPaint::Background)),
    ("Desk(Elevated)", Paint::Desk(DeskPaint::Elevated)),
    ("Desk(Hover)", Paint::Desk(DeskPaint::Hover)),
    ("Desk(Pressed)", Paint::Desk(DeskPaint::Pressed)),
    ("Desk(Selection)", Paint::Desk(DeskPaint::Selection)),
    (
        "Desk(SwitcherSelection)",
        Paint::Desk(DeskPaint::SwitcherSelection),
    ),
    ("Desk(Outline)", Paint::Desk(DeskPaint::Outline)),
    ("Desk(OuterOutline)", Paint::Desk(DeskPaint::OuterOutline)),
    ("Desk(BarDivider)", Paint::Desk(DeskPaint::BarDivider)),
    (
        "Desk(SwitchOffTrack)",
        Paint::Desk(DeskPaint::SwitchOffTrack),
    ),
    (
        "Desk(SwitchOffOutline)",
        Paint::Desk(DeskPaint::SwitchOffOutline),
    ),
    ("Desk(ContentShadow)", Paint::Desk(DeskPaint::ContentShadow)),
    ("Desk(Text)", Paint::Desk(DeskPaint::Text)),
    ("Desk(Muted)", Paint::Desk(DeskPaint::Muted)),
    ("Desk(Accent)", Paint::Desk(DeskPaint::Accent)),
    ("Desk(Success)", Paint::Desk(DeskPaint::Success)),
    ("Desk(Warning)", Paint::Desk(DeskPaint::Warning)),
    ("Desk(Danger)", Paint::Desk(DeskPaint::Danger)),
    ("Desk(DangerInk)", Paint::Desk(DeskPaint::DangerInk)),
    ("Desk(SliderWarning)", Paint::Desk(DeskPaint::SliderWarning)),
    (
        "Desk(TooltipSurface)",
        Paint::Desk(DeskPaint::TooltipSurface),
    ),
    (
        "Desk(TooltipOutline)",
        Paint::Desk(DeskPaint::TooltipOutline),
    ),
    ("Desk(TooltipInk)", Paint::Desk(DeskPaint::TooltipInk)),
    ("Desk(TooltipMuted)", Paint::Desk(DeskPaint::TooltipMuted)),
    (
        "Desk(RecordingIndicator)",
        Paint::Desk(DeskPaint::RecordingIndicator),
    ),
    (
        "Desk(PrivacyIndicator)",
        Paint::Desk(DeskPaint::PrivacyIndicator),
    ),
    (
        "Desk(SavingIndicator)",
        Paint::Desk(DeskPaint::SavingIndicator),
    ),
    (
        "Desk(NotificationBadge)",
        Paint::Desk(DeskPaint::NotificationBadge),
    ),
    (
        "Desk(SearchRowSeparator)",
        Paint::Desk(DeskPaint::SearchRowSeparator),
    ),
    ("Desk(NoteQuote)", Paint::Desk(DeskPaint::NoteQuote)),
    (
        "Desk(SearchSelectionOutline)",
        Paint::Desk(DeskPaint::SearchSelectionOutline),
    ),
    ("Desk(PreviewLight)", Paint::Desk(DeskPaint::PreviewLight)),
    ("Desk(PreviewDark)", Paint::Desk(DeskPaint::PreviewDark)),
    ("Desk(PreviewSheet)", Paint::Desk(DeskPaint::PreviewSheet)),
    (
        "Desk(CaptureWindowShade)",
        Paint::Desk(DeskPaint::CaptureWindowShade),
    ),
    (
        "Desk(CaptureRegionShade)",
        Paint::Desk(DeskPaint::CaptureRegionShade),
    ),
    (
        "Desk(RecordingShade)",
        Paint::Desk(DeskPaint::RecordingShade),
    ),
    (
        "Desk(CaptureHighlight)",
        Paint::Desk(DeskPaint::CaptureHighlight),
    ),
    ("Desk(CaptureInk)", Paint::Desk(DeskPaint::CaptureInk)),
    (
        "Desk(CaptureMarkerRing)",
        Paint::Desk(DeskPaint::CaptureMarkerRing),
    ),
    ("Desk(CaptureClose)", Paint::Desk(DeskPaint::CaptureClose)),
    (
        "Desk(CaptureCloseHover)",
        Paint::Desk(DeskPaint::CaptureCloseHover),
    ),
    (
        "Desk(CaptureClosePressed)",
        Paint::Desk(DeskPaint::CaptureClosePressed),
    ),
    ("Desk(Highlight)", Paint::Desk(DeskPaint::Highlight)),
    ("Desk(BadgeInk)", Paint::Desk(DeskPaint::BadgeInk)),
    ("Desk(Stage)", Paint::Desk(DeskPaint::Stage)),
];

/// The shadows a box can float with.
pub const ELEVATIONS: &[(&str, Elevation)] = &[
    ("Raised", Elevation::Raised),
    ("Floating", Elevation::Floating),
    ("Knob", Elevation::Knob),
];

/// The alignments `items` and `justify` take.
pub const ALIGNS: &[(&str, Align)] = &[
    ("Start", Align::Start),
    ("Center", Align::Center),
    ("End", Align::End),
    ("Between", Align::Between),
    ("Around", Align::Around),
];

/// The type ramp, largest first.
pub const TEXT_STYLES: &[(&str, TextStyle)] = &[
    ("HERO", HERO),
    ("TITLE", TITLE),
    ("PAGE_TITLE", PAGE_TITLE),
    ("HEADING", HEADING),
    ("SECTION", SECTION),
    ("EMPHASIS", EMPHASIS),
    ("BODY", BODY),
    ("VALUE", VALUE),
    ("NUMERIC", NUMERIC),
    ("LINK", LINK),
    ("EVENT_TITLE", EVENT_TITLE),
    ("CAPTION", CAPTION),
    ("BADGE", BADGE),
    ("OVERLINE", OVERLINE),
    ("CODE", CODE),
];

/// The borders a box can draw, by name.
pub const LINES: &[(&str, Line)] = &[
    ("Hairline", Line::Hairline),
    ("HairlineTop", Line::HairlineTop),
    ("HairlineRight", Line::HairlineRight),
    ("HairlineBottom", Line::HairlineBottom),
    ("Outline", Line::Outline),
    ("Edge(Accent)", Line::Edge(Paint::Accent)),
    ("Ring(Accent)", Line::Ring(Paint::Accent)),
    ("Quote(MutedFaint)", Line::Quote(Paint::MutedFaint)),
];

pub fn space(name: &str) -> Option<Space> {
    SPACES.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

pub fn radius(name: &str) -> Option<Radius> {
    RADII.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

pub fn dim(name: &str) -> Option<Dim> {
    DIMS.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

pub fn paint(name: &str) -> Option<Paint> {
    PAINTS.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

pub fn elevation(name: &str) -> Option<Elevation> {
    ELEVATIONS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, v)| *v)
}

pub fn align(name: &str) -> Option<Align> {
    ALIGNS.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

pub fn text_style(name: &str) -> Option<TextStyle> {
    TEXT_STYLES
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, v)| *v)
}

pub fn line(name: &str) -> Option<Line> {
    LINES.iter().find(|(key, _)| *key == name).map(|(_, v)| *v)
}

/// Whether two sizes are the same to the pixel grid the layout works on.
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// The space token worth `px` at `class`.
pub fn space_name(px: f32, class: SizeClass) -> Option<&'static str> {
    SPACES
        .iter()
        .find(|(_, space)| near(space.px_in(class), px))
        .map(|(name, _)| *name)
}

/// The radius token worth `px`. `Control` is named before `Window`.
pub fn radius_name(px: f32) -> Option<&'static str> {
    RADII
        .iter()
        .find(|(_, radius)| near(radius.px(), px))
        .map(|(name, _)| *name)
}

/// The box size worth `px` at `class`.
pub fn dim_name(px: f32, class: SizeClass) -> Option<&'static str> {
    dims(class)
        .into_iter()
        .find(|(_, dim)| near(dim.px_in(class), px))
        .map(|(name, _)| name)
}

/// Every box size worth `px` at `class`, the first of which `dim_name` names.
pub fn dim_names(px: f32, class: SizeClass) -> Vec<&'static str> {
    dims(class)
        .into_iter()
        .filter(|(_, dim)| near(dim.px_in(class), px))
        .map(|(name, _)| name)
        .collect()
}

/// The colour token that paints `colour` in `tokens`.
pub fn paint_name(colour: Color, tokens: &Tokens) -> Option<&'static str> {
    PAINTS
        .iter()
        .find(|(_, paint)| paint.color(tokens) == colour)
        .map(|(name, _)| *name)
}

/// The type style with this size, weight and face at `class`. Styles that
/// differ only in ink or tracking share a name; the first listed wins.
pub fn text_style_name(
    size: f32,
    weight: FontWeight,
    mono: bool,
    class: SizeClass,
) -> Option<&'static str> {
    TEXT_STYLES
        .iter()
        .find(|(_, style)| {
            near(style.size.px_in(class), size) && style.weight == weight && style.mono == mono
        })
        .map(|(name, _)| *name)
}

/// The regular text weight, what text has when it declares none.
pub const REGULAR: FontWeight = FontWeight::NORMAL;

/// A weight by name, or its number when it has none.
pub fn weight_text(weight: FontWeight) -> String {
    let named = [
        (FontWeight::LIGHT, "light"),
        (FontWeight::NORMAL, "regular"),
        (FontWeight::MEDIUM, "medium"),
        (FontWeight::SEMI_BOLD, "semibold"),
        (FontWeight::BOLD, "bold"),
    ];
    match named.iter().find(|(w, _)| *w == weight) {
        Some((_, name)) => name.to_string(),
        None => format!("{weight:?}"),
    }
}
